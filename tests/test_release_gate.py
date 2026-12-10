"""The release gate goes red on a known-bad input at every gate, and green only on one all-green input.

Each test runs the real `scripts/release-gate.sh` over a real git repository and an evidence directory it built, and reads the
table the script prints. The one seam is the branch-protection answer, a file named by RELEASE_GATE_PROTECTION_FILE instead of
the `gh` call; the diffctx binary under test is a stand-in executable that prints the provenance a real one would.
"""

import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

import pytest
import yaml

ROOT = Path(__file__).resolve().parent.parent
pytestmark = pytest.mark.skipif(os.name == "nt", reason="the gate is a POSIX bash script")
SCRIPT = ROOT / "scripts" / "release-gate.sh"
TABLE = tomllib.loads((ROOT / "eval" / "oracle" / "release.toml").read_text(encoding="utf-8"))
RESERVED = {
    "evidence",
    "rows_of",
    "budgets",
    "required",
    "zero",
    "names_all",
    "data_among",
    "upper_bound_numerator",
    "tier_table_tag",
    "manifest",
    "repo",
    "branch",
}
EVIDENCE_GATES = [name for name, spec in TABLE.items() if "evidence" in spec]
OTHER = "d" * 40
RELEASE_SEAM = "RELEASE_GATE_PROTECTION_FILE"
GH_SEAM = "RELEASE_GATE_GH"
CD = yaml.safe_load((ROOT / ".github" / "workflows" / "cd.yml").read_text(encoding="utf-8"))
SUFFIXES = ("_max", "_min", "_below", "_is")

CELL = {
    "language": "python",
    "relation": "calls",
    "n": 300,
    "false": 0,
    "upper_bound": 0.01,
    "data": ["seed-3", "seed-4", "seed-5", "seed-6"],
    "recall": 0.90,
    "controls": 1,
    "controls_failed": 0,
}
TREE_VERSION = "2.0.0rc3"
SMOKE_CHECKS = TABLE["smoke"]["checks"]["names_all"]
JUDGES = TABLE["tier_phrasing"]["judges"]["names_all"]
MANIFEST = b'{"set": "owner5", "repositories": 5}\n'
GREEN_EVIDENCE = {
    "ci": {"jobs": 38, "failed": 0, "unfinished": 0},
    "identity_b": {"rc": 0, "passed": 17, "failed": 0, "violations": 0, "remainder": 0},
    "mutations": {"rc": 0, "killed": 11, "survived": 0, "occurrence_survivors": 0, "decide_survivors": 0},
    "ext": {"judged": 12, "unresolved_false_absences": 0},
    "dyn": {"probes": 207, "false_absence": 0, "false_complete": 0, "hedged": 197},
    "hedge": {"cases": 900, "regressions": 0, "share_delta": 0.04},
    "ac5": {"found": 34, "noise_share": 0.5},
    "git_processes": {"rc": 0, "impact": 26, "pack": 15, "locate": 15, "symbol": 12},
    "cpu_vs_1_20_0": {"locate": 1.05, "pack": 1.05, "impact": 1.9, "symbol": 1.8},
    "determinism": {"cells": 30, "runs": 5, "mismatched": 0, "symbol_spread": 0.003},
    "p95": {
        "impact_warm_seconds": 4.9,
        "symbol_warm_seconds": 3.0,
        "hook_in_budget": True,
        "hook_partial_deadline_repeats": 0,
        "impact_cold_seconds": 9.0,
        "symbol_cold_seconds": 6.0,
        "set": "owner5",
        "cache_hit_share_second_run": 0.90,
        "evictions_second_run": 0,
    },
    "budget": {"rc": 0, "dormant_paths": 0},
    "verifier": {"verdict": "PASS"},
    "holdout": {"set": "seed-2", "first_run": True},
    "precise": {"cells": [CELL], "readme_mismatch": 0},
    "traceability": {"issues": 120, "unlisted": 0, "unlabelled": 0},
    "doors": {"hook_property_bash3": True, "hook_property_bash5": True, "door_parity_mismatches": 0},
    "channel_parity": {"version": "2.0.0-rc.3", "channels": 7, "mismatched": 0},
    "cache_bitcheck": {"samples": 30, "mismatched": 0},
    "soak": {
        "reviews": 300,
        "apps_reviews": 50,
        "working_days": 5,
        "partial_deadline": 3,
        "partial_deadline_share": 0.01,
        "delivery_breaks": 0,
        "mcp_failures": 0,
        "per_repo": [
            {"repo": "apps/a", "reviews": 50, "partial_deadline": 0},
            {"repo": "b", "reviews": 250, "partial_deadline": 3},
        ],
    },
    "replay": {
        "checks": 120,
        "replayed": 50,
        "partial_deadline": 0,
        "partial_deadline_share": 0.01,
        "per_repo": [{"repo": "b", "replayed": 50}],
        "log_window": {"from": "2026-11-28", "to": "2026-12-03"},
    },
    "tier_phrasing": {"judges": [{"name": name, "passed": True} for name in JUDGES]},
    "smoke": {
        "version": "2.0.0-rc.3",
        "channel": "pypi",
        "checks": [{"name": name, "passed": True, "detail": "ok"} for name in SMOKE_CHECKS],
        "passed": True,
    },
    "sonar": {"quality_gate": "OK"},
}
NEW_FLAT_GATES = ["traceability", "doors", "channel_parity", "cache_bitcheck", "soak", "replay", "smoke", "sonar"]
PROTECTION = {
    "enforce_admins": {"enabled": False},
    "required_status_checks": {"contexts": ["Lint & Type Check"], "checks": [{"context": "Rust diffctx tests"}]},
}


def verdict_lines(**failing: int) -> list[dict]:
    """The `verdict` of a report.json: the gates the table requires, each passing unless `failing` gives it a value."""
    lines = []
    for name in TABLE["scip_oracle"]["required"]:
        value = failing.get(name.split(".")[1], 0)
        status = "fail" if value else "pass"
        lines.append({"gate": name, "source": "oracle cells", "status": status, "value": value, "limit": "<= 0", "detail": ""})
    return lines


def holdout_lines(**failing: object) -> list[dict]:
    """The `verdict` of a seed round: the required lines pass, the `zero` ones are read counts (0 unless `failing` says)."""
    lines = verdict_lines(**{k: v for k, v in failing.items() if f"safety.{k}" in TABLE["holdout"]["required"]})
    lines = [line for line in lines if line["gate"] in TABLE["holdout"]["required"]]
    for name in TABLE["holdout"]["zero"]:
        lines.append(
            {
                "gate": name,
                "source": "oracle answers",
                "status": "read",
                "value": failing.get(name.split(".")[1], 0),
                "limit": "read",
                "detail": "",
            }
        )
    return lines


def git(repo: Path, *args: str) -> str:
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")} | {"GIT_CONFIG_GLOBAL": os.devnull}
    done = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, check=True, env=env)
    return done.stdout.strip()


def commit_lists(repo: Path, tree_version: str = TREE_VERSION, **rows: str) -> str:
    """One commit holding both D5 list files (a header comment and the given rows, by list name) and the tree's version."""
    version_file = repo / TABLE["smoke"]["tree_version_file"]
    version_file.parent.mkdir(parents=True, exist_ok=True)
    version_file.write_text(f'__version__ = "{tree_version}"\n', encoding="utf-8")
    git(repo, "add", TABLE["smoke"]["tree_version_file"])
    for name, path in TABLE["d5_lists"]["rows_of"].items():
        file = repo / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text("# a comment\n\n" + rows.get(name, ""), encoding="utf-8")
        git(repo, "add", path)
    git(repo, "-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "lists")
    return git(repo, "rev-parse", "HEAD")


class Setup:
    def __init__(self, root: Path) -> None:
        self.repo = root / "repo"
        self.repo.mkdir()
        git(self.repo, "init", "-q", "-b", "main")
        self.sha = commit_lists(self.repo)
        git(self.repo, "tag", TABLE["precise"]["tier_table_tag"])
        self.evidence = root / "evidence"
        self.evidence.mkdir()
        self.evidence_repo = root / "evidence-repo"
        (self.evidence_repo / "sets").mkdir(parents=True)
        self.manifest = self.evidence_repo / TABLE["p95"]["manifest"]
        self.manifest.write_bytes(MANIFEST)
        self.protection = root / "protection.json"
        self.protection.write_text(json.dumps(PROTECTION), encoding="utf-8")
        self.binary = self.stand_in_binary(root, self.sha)
        for name, fields in GREEN_EVIDENCE.items():
            self.write(name, fields)
        for budget in TABLE["scip_oracle"]["budgets"]:
            self.write_oracle(budget, verdict_lines())
        for budget in TABLE["holdout"]["budgets"]:
            self.write_oracle(budget, holdout_lines(), prefix="holdout")
        self.gh_log = root / "gh.log"
        self.gh_status = root / "gh-status.json"
        self.gh = self.stand_in_gh(root)
        self.environment = {
            "RELEASE_GATE_PYTHON": sys.executable,
            RELEASE_SEAM: str(self.protection),
            GH_SEAM: str(self.gh),
            "GH_LOG": str(self.gh_log),
            "GH_STATUS": str(self.gh_status),
        }

    def write(self, gate: str, fields: dict, sha: str | None = None) -> None:
        """The gate's evidence; `precise` and `p95` carry what ties them to this repository unless `fields` say otherwise."""
        ties = {
            "precise": {"tier_table_sha": self.sha},
            "p95": {"set_manifest_sha256": hashlib.sha256(MANIFEST).hexdigest()},
        }
        path = self.evidence / TABLE[gate]["evidence"]
        path.write_text(json.dumps({"sha": sha or self.sha, **ties.get(gate, {}), **fields}), encoding="utf-8")

    def drop(self, gate: str, *fields: str) -> None:
        path = self.evidence / TABLE[gate]["evidence"]
        data = json.loads(path.read_text(encoding="utf-8"))
        path.write_text(json.dumps({k: v for k, v in data.items() if k not in fields}), encoding="utf-8")

    def write_oracle(self, budget: str, verdict: list[dict], sha: str | None = None, prefix: str = "oracle") -> None:
        directory = self.evidence / f"{prefix}-{budget}"
        directory.mkdir(exist_ok=True)
        (directory / "sha").write_text((sha or self.sha) + "\n", encoding="utf-8")
        (directory / "report.json").write_text(json.dumps({"verdict": verdict}), encoding="utf-8")

    def stand_in_binary(self, root: Path, build: str | None, name: str = "diffctx") -> Path:
        engine = {"name": "diffctx", "version": "2.0.0", **({"build": build} if build else {})}
        path = root / name
        path.write_text(f"#!/bin/sh\ncat <<'JSON'\n{json.dumps({'provenance': {'engine': engine}})}\nJSON\n", encoding="utf-8")
        path.chmod(0o755)
        return path

    def stand_in_gh(self, root: Path) -> Path:
        """A `gh` that logs each call (one argument per line, `---` after) and answers a status read from a file."""
        path = root / "gh"
        path.write_text(
            '#!/bin/sh\nfor a in "$@"; do printf \'%s\\n\' "$a" >> "$GH_LOG"; done\necho --- >> "$GH_LOG"\n'
            'case "$2" in */status) cat "$GH_STATUS" || exit 1 ;; esac\n',
            encoding="utf-8",
        )
        path.chmod(0o755)
        return path

    def gh_calls(self) -> list[list[str]]:
        if not self.gh_log.is_file():
            return []
        blocks = self.gh_log.read_text(encoding="utf-8").split("---\n")
        return [block.splitlines() for block in blocks if block]

    def run(
        self, sha: str | None = None, binary: Path | None = None, with_binary: bool = True, extra: tuple[str, ...] = ()
    ) -> tuple[int, str, list[tuple[str, ...]]]:
        command = [str(SCRIPT), "--sha", sha or self.sha, "--evidence", str(self.evidence), "--repo", str(self.repo)]
        command += ["--evidence-repo", str(self.evidence_repo)]
        if with_binary:
            command += ["--binary", str(binary or self.binary)]
        command += extra
        done = subprocess.run(command, capture_output=True, text=True, check=False, env={**os.environ, **self.environment})
        lines = [line for line in done.stdout.splitlines() if line.startswith("| ")]
        return done.returncode, done.stdout, [tuple(c.strip() for c in line.strip("| ").split(" | ")) for line in lines[2:]]


@pytest.fixture
def gate(tmp_path: Path) -> Setup:
    return Setup(tmp_path)


def verdicts(rows: list[tuple[str, ...]], gate: str) -> set[str]:
    return {row[5] for row in rows if row[0] == gate or row[0].startswith(f"{gate}[")}


def assert_red(result: tuple[int, str, list[tuple[str, ...]]], gate: str, check: str | None = None) -> None:
    code, out, rows = result
    assert code == 1, out
    assert any(
        (row[0] == gate or row[0].startswith(f"{gate}[")) and row[5] == "RED" and (check is None or row[1] == check)
        for row in rows
    ), out


def test_all_green_input_passes_and_writes_the_evidence_file(gate: Setup) -> None:
    code, out, rows = gate.run()
    assert code == 0, out
    assert {row[5] for row in rows} == {"GREEN"}
    assert "Lint & Type Check" in out and "Rust diffctx tests" in out
    assert (gate.evidence / f"EVIDENCE_{gate.sha}.md").read_text(encoding="utf-8").startswith(f"# Release gates for {gate.sha}")


def test_an_abbreviated_sha_is_resolved_to_the_commit(gate: Setup) -> None:
    code, out, _ = gate.run(sha=gate.sha[:9])
    assert code == 0, out


def test_a_sha_that_is_no_commit_is_refused(gate: Setup) -> None:
    code, _, _ = gate.run(sha=OTHER)
    assert code == 2


@pytest.mark.parametrize("budget", TABLE["scip_oracle"]["budgets"])
@pytest.mark.parametrize("name", ["not_ours_by_place", "false_fold", "incomplete_complete"])
def test_one_false_absence_fold_or_complete_is_red_at_every_budget(gate: Setup, budget: str, name: str) -> None:
    gate.write_oracle(budget, verdict_lines(**{name: 1}))
    assert_red(gate.run(), f"scip_oracle[{budget}]", f"safety.{name}")


def test_an_oracle_line_without_the_pass_status_is_not_measured(gate: Setup) -> None:
    lines = verdict_lines()
    lines[0]["status"] = "not decided: no fresh mark"
    gate.write_oracle("uncapped", lines)
    code, out, rows = gate.run()
    assert code == 1 and "NOT MEASURED" in verdicts(rows, "scip_oracle"), out


def test_a_failing_line_of_an_unrequired_oracle_gate_is_red(gate: Setup) -> None:
    gate.write_oracle("default", [*verdict_lines(), {"gate": "ac5.noise", "source": "head", "status": "fail", "value": 0.95}])
    assert_red(gate.run(), "scip_oracle[default]", "other gates")


@pytest.mark.parametrize("field", ["impact", "pack", "locate", "symbol"])
def test_git_processes_one_over_the_ceiling_is_red(gate: Setup, field: str) -> None:
    ceiling = TABLE["git_processes"][f"{field}_max"]
    gate.write("git_processes", {**GREEN_EVIDENCE["git_processes"], field: ceiling + 1})
    assert_red(gate.run(), "git_processes", field)


@pytest.mark.parametrize("field", ["locate", "pack"])
def test_a_cpu_ratio_over_its_ceiling_is_red(gate: Setup, field: str) -> None:
    gate.write("cpu_vs_1_20_0", {**GREEN_EVIDENCE["cpu_vs_1_20_0"], field: TABLE["cpu_vs_1_20_0"][f"{field}_max"] + 0.01})
    assert_red(gate.run(), "cpu_vs_1_20_0", field)


@pytest.mark.parametrize("name", EVIDENCE_GATES)
def test_evidence_of_another_commit_is_refused_at_every_gate(gate: Setup, name: str) -> None:
    gate.write(name, GREEN_EVIDENCE[name], sha=OTHER)
    assert_red(gate.run(), name, "sha")


@pytest.mark.parametrize("budget", TABLE["scip_oracle"]["budgets"])
def test_an_oracle_run_of_another_commit_is_refused(gate: Setup, budget: str) -> None:
    gate.write_oracle(budget, verdict_lines(), sha=OTHER)
    assert_red(gate.run(), f"scip_oracle[{budget}]", "sha")


def test_a_binary_built_from_another_commit_is_refused(gate: Setup) -> None:
    assert_red(gate.run(binary=gate.stand_in_binary(gate.evidence.parent, OTHER, "other")), "binary")


def test_a_binary_without_a_build_stamp_is_refused(gate: Setup) -> None:
    assert_red(gate.run(binary=gate.stand_in_binary(gate.evidence.parent, None, "source")), "binary")


@pytest.mark.parametrize("field", ["occurrence_survivors", "decide_survivors", "survived"])
def test_a_surviving_mutant_is_red(gate: Setup, field: str) -> None:
    gate.write("mutations", {**GREEN_EVIDENCE["mutations"], field: 1})
    assert_red(gate.run(), "mutations", field)


def test_fewer_killed_mutants_than_the_table_demands_is_red(gate: Setup) -> None:
    gate.write("mutations", {**GREEN_EVIDENCE["mutations"], "killed": TABLE["mutations"]["killed_min"] - 1})
    assert_red(gate.run(), "mutations", "killed")


@pytest.mark.parametrize("name", [n for n in EVIDENCE_GATES if "rc_is" in TABLE[n]])
def test_a_suite_with_a_nonzero_rc_is_red_whatever_else_it_says(gate: Setup, name: str) -> None:
    gate.write(name, {**GREEN_EVIDENCE[name], "rc": 101})
    assert_red(gate.run(), name, "rc")


def test_a_gate_with_no_evidence_file_is_not_measured_and_fails_the_run(gate: Setup) -> None:
    for name in EVIDENCE_GATES:
        (gate.evidence / TABLE[name]["evidence"]).unlink()
    for budget in TABLE["holdout"]["budgets"]:
        shutil.rmtree(gate.evidence / f"holdout-{budget}")
    code, out, rows = gate.run()
    assert code == 1, out
    for name in EVIDENCE_GATES:
        assert verdicts(rows, name) == {"NOT MEASURED"}, name


def test_a_missing_oracle_run_or_binary_or_protection_is_not_measured(gate: Setup) -> None:
    for budget in TABLE["scip_oracle"]["budgets"]:
        (gate.evidence / f"oracle-{budget}" / "report.json").unlink()
        (gate.evidence / f"holdout-{budget}" / "report.json").unlink()
    gate.protection.write_text("{}", encoding="utf-8")
    code, out, rows = gate.run(with_binary=False)
    assert code == 1, out
    for budget in TABLE["holdout"]["budgets"]:
        assert verdicts(rows, f"holdout[{budget}]") == {"NOT MEASURED"}, budget
    for name in ("scip_oracle", "binary", "branch_protection"):
        assert verdicts(rows, name) == {"NOT MEASURED"}, name


def field_of(key: str) -> str:
    return next((key.removesuffix(s) for s in SUFFIXES if key.endswith(s)), key)


CHECKED_FIELDS = [(name, field_of(key)) for name in GREEN_EVIDENCE for key in TABLE[name] if key not in RESERVED]


@pytest.mark.parametrize(("name", "field"), [(n, f) for n, f in CHECKED_FIELDS if f in GREEN_EVIDENCE[n]])
def test_a_field_the_evidence_lacks_is_not_measured_not_a_pass(gate: Setup, name: str, field: str) -> None:
    gate.drop(name, field)
    code, out, rows = gate.run()
    assert code == 1, out
    assert any(row[0] == name and row[1] == field and row[5] == "NOT MEASURED" for row in rows), out


def test_a_vacuous_run_with_no_probes_is_not_a_pass(gate: Setup) -> None:
    gate.write("dyn", {**GREEN_EVIDENCE["dyn"], "probes": 0})
    assert_red(gate.run(), "dyn", "probes")


def violating(key: str, limit: object) -> object:
    """The nearest value that breaks `<field><suffix> = limit`."""
    if key.endswith("_max"):
        return limit + 1
    if key.endswith("_min"):
        return limit - 0.01 if isinstance(limit, float) else limit - 1
    if isinstance(limit, bool):
        return not limit
    return "BROKEN" if isinstance(limit, str) else limit + 1


FLAT_THRESHOLDS = [
    (name, key, limit)
    for name in NEW_FLAT_GATES
    for key, limit in TABLE[name].items()
    if key not in RESERVED and key.endswith(SUFFIXES)
]


@pytest.mark.parametrize(("name", "key", "limit"), FLAT_THRESHOLDS)
def test_a_new_gate_one_step_past_a_threshold_is_red(gate: Setup, name: str, key: str, limit: object) -> None:
    field = field_of(key)
    gate.write(name, {**GREEN_EVIDENCE[name], field: violating(key, limit)})
    assert_red(gate.run(), name, field)


def test_a_new_gate_on_its_thresholds_is_green(gate: Setup) -> None:
    code, out, rows = gate.run()
    assert code == 0, out
    for name in [*NEW_FLAT_GATES, "holdout", "precise", "p95", "tier_phrasing"]:
        assert verdicts(rows, name) == {"GREEN"}, name


CONTRACT = {
    "traceability": {"unlisted_max": 0, "unlabelled_max": 0},
    "doors": {"hook_property_bash3_is": True, "hook_property_bash5_is": True, "door_parity_mismatches_max": 0},
    "channel_parity": {"mismatched_max": 0},
    "cache_bitcheck": {"samples_min": 30, "mismatched_max": 0},
    "soak": {
        "reviews_min": 300,
        "apps_reviews_min": 50,
        "working_days_min": 5,
        "partial_deadline_share_max": 0.01,
        "delivery_breaks_max": 0,
        "mcp_failures_max": 0,
    },
    "replay": {"replayed_min": 50, "partial_deadline_share_max": 0.01},
    "tier_phrasing.judges": {"names_all": ["ac5", "ext", "dyn", "scoreboard"], "passed_is": True},
    "smoke": {"passed_is": True},
    "smoke.checks": {
        "names_all": ["cli_version", "cli_diff", "cli_impact", "cli_symbol", "mcp_initialize", "mcp_tools_list", "mcp_call"],
        "passed_is": True,
    },
    "sonar": {"quality_gate_is": "OK"},
    "holdout": {
        "first_run_is": True,
        "required": ["safety.incomplete_complete", "safety.false_fold"],
        "zero": ["safety.silent_loss"],
    },
    "precise": {"cells_min": 1, "readme_mismatch_max": 0},
    "precise.cells": {
        "false_max": 0,
        "n_min": 300,
        "recall_min": 0.90,
        "controls_min": 1,
        "controls_failed_max": 0,
    },
    "p95": {"set_is": "owner5", "cache_hit_share_second_run_min": 0.90},
}


@pytest.mark.parametrize("path", CONTRACT)
def test_the_new_gates_hold_the_numbers_of_the_contract(path: str) -> None:
    table = TABLE
    for part in path.split("."):
        table = table[part]
    assert {key: table[key] for key in CONTRACT[path]} == CONTRACT[path]


def test_the_soak_counts_checks_not_fires_and_the_owners_hundredth(gate: Setup) -> None:
    assert {key: TABLE["soak"][key] for key in ("reviews_min", "apps_reviews_min", "partial_deadline_share_max")} == {
        "reviews_min": 300,
        "apps_reviews_min": 50,
        "partial_deadline_share_max": 0.01,
    }
    assert "fires_min" not in TABLE["soak"]
    gate.write("soak", {**GREEN_EVIDENCE["soak"], "partial_deadline_share": 0.011})
    assert_red(gate.run(), "soak", "partial_deadline_share")


def test_a_soak_without_its_per_repo_table_is_not_measured(gate: Setup) -> None:
    gate.drop("soak", "per_repo")
    code, out, rows = gate.run()
    assert code == 1 and [r[5] for r in rows if r[0] == "soak" and r[1] == "per_repo"] == ["NOT MEASURED"], out


HOLDOUT_LINES = [*TABLE["holdout"]["required"], *TABLE["holdout"]["zero"]]


@pytest.mark.parametrize("budget", TABLE["holdout"]["budgets"])
@pytest.mark.parametrize("name", HOLDOUT_LINES)
def test_one_loss_on_the_holdout_is_red_at_every_budget(gate: Setup, budget: str, name: str) -> None:
    gate.write_oracle(budget, holdout_lines(**{name.split(".")[1]: 1}), prefix="holdout")
    assert_red(gate.run(), f"holdout[{budget}]", name)


@pytest.mark.parametrize("name", HOLDOUT_LINES)
def test_a_holdout_line_that_is_missing_or_undecided_is_not_measured(gate: Setup, name: str) -> None:
    lines = [line for line in holdout_lines() if line["gate"] != name]
    gate.write_oracle("default", lines, prefix="holdout")
    code, out, rows = gate.run()
    assert code == 1 and any(r[0] == "holdout[default]" and r[1] == name and r[5] == "NOT MEASURED" for r in rows), out
    undecided = [{**line, "status": "not decided: no fresh mark"} for line in holdout_lines() if line["gate"] == name]
    gate.write_oracle("default", [line for line in holdout_lines() if line["gate"] != name] + undecided, prefix="holdout")
    code, out, rows = gate.run()
    assert code == 1 and any(r[0] == "holdout[default]" and r[1] == name and r[5] == "NOT MEASURED" for r in rows), out


def test_a_seed_set_measured_before_is_not_a_holdout(gate: Setup) -> None:
    gate.write("holdout", {**GREEN_EVIDENCE["holdout"], "first_run": False})
    assert_red(gate.run(), "holdout", "first_run")


@pytest.mark.parametrize("budget", TABLE["holdout"]["budgets"])
def test_a_holdout_run_of_another_commit_is_refused(gate: Setup, budget: str) -> None:
    gate.write_oracle(budget, holdout_lines(), sha=OTHER, prefix="holdout")
    assert_red(gate.run(), f"holdout[{budget}]", "sha")


def test_a_failing_line_of_another_oracle_gate_does_not_fail_the_holdout(gate: Setup) -> None:
    extra = {"gate": "ac5.noise", "source": "head", "status": "fail", "value": 0.95}
    gate.write_oracle("default", [*holdout_lines(), extra], prefix="holdout")
    code, out, rows = gate.run()
    assert code == 0, out
    assert verdicts(rows, "holdout") == {"GREEN"}


CELL_THRESHOLDS = [(key, limit) for key, limit in TABLE["precise"]["cells"].items() if key.endswith(SUFFIXES)]
CELL_ROWS = [("go", "calls"), ("rust", "imports")]


def cell_rows(gate: Setup, cells: list) -> list[tuple[str, ...]]:
    gate.write("precise", {**GREEN_EVIDENCE["precise"], "cells": cells})
    code, out, rows = gate.run()
    assert code == (1 if any(row[5] != "GREEN" for row in rows) else 0), out
    return [row for row in rows if row[0] == "precise"]


@pytest.mark.parametrize(("key", "limit"), CELL_THRESHOLDS)
def test_one_precise_cell_past_a_threshold_is_red_and_named(gate: Setup, key: str, limit: object) -> None:
    field = field_of(key)
    good = {**CELL, "language": "rust", "relation": "imports"}
    bad = {**CELL, "language": "go", "relation": "calls", field: violating(key, limit)}
    if field == "n":
        bad["upper_bound"] = 3 / bad["n"]
    reds = [row for row in cell_rows(gate, [good, bad, good]) if row[5] != "GREEN"]
    assert [(row[1], row[5]) for row in reds] == [(f"go/calls {field}", "RED")]


@pytest.mark.parametrize("field", [key for key in CELL if key not in ("language", "relation")])
def test_a_precise_cell_missing_a_field_is_not_measured(gate: Setup, field: str) -> None:
    cell = {k: v for k, v in CELL.items() if k != field}
    bad = [row for row in cell_rows(gate, [CELL, {**cell, "language": "go"}]) if row[5] != "GREEN"]
    assert bad and {row[5] for row in bad} == {"NOT MEASURED"} and all(row[1].startswith("go/calls") for row in bad), bad


@pytest.mark.parametrize(
    ("bound", "n", "verdict"),
    [
        (0.0101, 300, "RED"),
        (0.01, 600, "RED"),
        (0.0, 300, "RED"),
        (0.01 + 1e-10, 300, "GREEN"),
        (3 / 301, 301, "GREEN"),
        (0.01 + 1e-8, 300, "RED"),
    ],
)
def test_the_upper_bound_must_be_three_over_n(gate: Setup, bound: float, n: int, verdict: str) -> None:
    rows = cell_rows(gate, [{**CELL, "n": n, "upper_bound": bound}])
    assert [row[5] for row in rows if row[1] == "python/calls upper_bound"] == [verdict], rows


@pytest.mark.parametrize(
    ("data", "verdict"),
    [
        (["seed-3"], "GREEN"),
        (["seed-6", "seed-5"], "GREEN"),
        (["seed-2"], "RED"),
        (["seed-3", "seed-2"], "RED"),
        (["seed-7", "seed-8"], "GREEN"),
        (["seed-9"], "RED"),
        (["visible"], "RED"),
        ([], "RED"),
    ],
)
def test_a_precise_cell_may_name_only_the_blind_sets(gate: Setup, data: list[str], verdict: str) -> None:
    rows = cell_rows(gate, [{**CELL, "data": data}])
    assert [row[5] for row in rows if row[1] == "python/calls data"] == [verdict], rows


def test_the_blind_sets_of_the_table_are_exactly_seed_3_to_8() -> None:
    assert TABLE["precise"]["cells"]["data_among"] == [f"seed-{n}" for n in range(3, 9)]
    assert TABLE["precise"]["cells"]["upper_bound_numerator"] == 3


def test_no_precise_cell_is_red_not_a_vacuous_pass(gate: Setup) -> None:
    gate.write("precise", {**GREEN_EVIDENCE["precise"], "cells": []})
    assert_red(gate.run(), "precise", "cells")


def test_a_precise_cell_that_is_no_object_is_red(gate: Setup) -> None:
    gate.write("precise", {**GREEN_EVIDENCE["precise"], "cells": [CELL, "python/calls"]})
    assert_red(gate.run(), "precise", "cells[1]")


def test_a_readme_that_disagrees_with_the_precise_cells_is_red(gate: Setup) -> None:
    gate.write("precise", {**GREEN_EVIDENCE["precise"], "readme_mismatch": 1})
    assert_red(gate.run(), "precise", "readme_mismatch")


def tier_row(gate: Setup) -> str:
    code, out, rows = gate.run()
    (row,) = [r for r in rows if r[0] == "precise" and r[1] == "tier_table_sha"]
    assert code == (0 if row[5] == "GREEN" else 1), out
    return row[5]


def test_the_tier_table_sha_is_the_commit_the_freeze_tag_names(gate: Setup) -> None:
    assert tier_row(gate) == "GREEN"
    gate.write("precise", {**GREEN_EVIDENCE["precise"], "tier_table_sha": OTHER})
    assert tier_row(gate) == "RED"


def test_a_tier_table_not_yet_frozen_is_not_measured(gate: Setup) -> None:
    git(gate.repo, "tag", "-d", TABLE["precise"]["tier_table_tag"])
    assert tier_row(gate) == "NOT MEASURED"


def test_a_precise_evidence_without_its_tier_table_sha_is_not_measured(gate: Setup) -> None:
    gate.drop("precise", "tier_table_sha")
    assert tier_row(gate) == "NOT MEASURED"


def test_a_freeze_that_is_not_an_ancestor_of_the_measured_commit_is_red(gate: Setup) -> None:
    git(gate.repo, "checkout", "-q", "--orphan", "side")
    git(gate.repo, "-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "--allow-empty", "-m", "side")
    side = git(gate.repo, "rev-parse", "HEAD")
    git(gate.repo, "tag", "-f", TABLE["precise"]["tier_table_tag"], side)
    gate.write("precise", {**GREEN_EVIDENCE["precise"], "tier_table_sha": side})
    assert tier_row(gate) == "RED"


@pytest.mark.parametrize("name", ["smoke", "tier_phrasing"])
def test_a_named_check_that_is_absent_is_not_measured(gate: Setup, name: str) -> None:
    field, names = ("checks", SMOKE_CHECKS) if name == "smoke" else ("judges", JUDGES)
    for gone in names:
        kept = [item for item in GREEN_EVIDENCE[name][field] if item["name"] != gone]
        gate.write(name, {**GREEN_EVIDENCE[name], field: kept})
        code, out, rows = gate.run()
        assert code == 1, out
        assert [row[5] for row in rows if row[0] == name and row[1] == gone] == ["NOT MEASURED"], (gone, out)


@pytest.mark.parametrize("name", ["smoke", "tier_phrasing"])
def test_a_named_check_that_failed_is_red_and_one_without_a_verdict_is_not_measured(gate: Setup, name: str) -> None:
    field, names = ("checks", SMOKE_CHECKS) if name == "smoke" else ("judges", JUDGES)
    for failed in names:
        items = [{**i, "passed": False} if i["name"] == failed else i for i in GREEN_EVIDENCE[name][field]]
        gate.write(name, {**GREEN_EVIDENCE[name], field: items})
        assert_red(gate.run(), name, f"{failed} passed")
        undecided = [{k: v for k, v in i.items() if k != "passed"} if i["name"] == failed else i for i in items]
        gate.write(name, {**GREEN_EVIDENCE[name], field: undecided})
        code, out, rows = gate.run()
        assert code == 1 and [r[5] for r in rows if r[0] == name and r[1] == f"{failed} passed"] == ["NOT MEASURED"], out


def test_a_smoke_that_says_passed_while_a_check_failed_is_red_on_the_check(gate: Setup) -> None:
    items = [{**c, "passed": c["name"] != "mcp_call"} for c in GREEN_EVIDENCE["smoke"]["checks"]]
    gate.write("smoke", {**GREEN_EVIDENCE["smoke"], "checks": items, "passed": True})
    assert_red(gate.run(), "smoke", "mcp_call passed")


def test_a_smoke_of_the_version_the_tree_carries_is_green_in_either_spelling(gate: Setup) -> None:
    for spelling in ("2.0.0-rc.3", TREE_VERSION):
        gate.write("smoke", {**GREEN_EVIDENCE["smoke"], "version": spelling})
        assert verdicts(gate.run()[2], "smoke") == {"GREEN"}, spelling


def test_a_smoke_of_a_version_other_than_the_trees_is_red(gate: Setup, tmp_path: Path) -> None:
    other = tmp_path / "other"
    other.mkdir()
    git(other, "init", "-q", "-b", "main")
    sha = commit_lists(other, tree_version="2.0.0rc4")
    gate.write("smoke", GREEN_EVIDENCE["smoke"], sha=sha)
    code, out, rows = gate.run(sha=sha, extra=("--repo", str(other)))
    assert code == 1 and [r[5] for r in rows if r[0] == "smoke" and r[1] == "version"] == ["RED"], out


def test_a_smoke_without_a_version_or_a_tree_without_one_is_not_measured(gate: Setup, tmp_path: Path) -> None:
    gate.drop("smoke", "version")
    code, out, rows = gate.run()
    assert code == 1 and [r[5] for r in rows if r[0] == "smoke" and r[1] == "version"] == ["NOT MEASURED"], out
    bare = tmp_path / "bare"
    bare.mkdir()
    git(bare, "init", "-q", "-b", "main")
    git(bare, "-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "--allow-empty", "-m", "no version")
    sha = git(bare, "rev-parse", "HEAD")
    gate.write("smoke", GREEN_EVIDENCE["smoke"], sha=sha)
    code, out, rows = gate.run(sha=sha, extra=("--repo", str(bare)))
    assert [r[5] for r in rows if r[0] == "smoke" and r[1] == "version"] == ["NOT MEASURED"], out


def test_a_smoke_of_another_commit_is_refused(gate: Setup) -> None:
    gate.write("smoke", GREEN_EVIDENCE["smoke"], sha=OTHER)
    assert_red(gate.run(), "smoke", "sha")


P95_PRECONDITIONS = [
    ("another set", {"set": "all"}),
    ("a stale manifest", {"set_manifest_sha256": "0" * 64}),
    ("a cold second run", {"cache_hit_share_second_run": 0.89}),
]


@pytest.mark.parametrize(("what", "fields"), P95_PRECONDITIONS)
def test_a_p95_off_its_preconditions_is_not_measured_however_fast(gate: Setup, what: str, fields: dict) -> None:
    gate.write("p95", {**GREEN_EVIDENCE["p95"], **fields, "impact_warm_seconds": 99.0})
    code, out, rows = gate.run()
    assert code == 1 and verdicts(rows, "p95") == {"NOT MEASURED"}, (what, out)


@pytest.mark.parametrize("field", ["set", "set_manifest_sha256", "cache_hit_share_second_run"])
def test_a_p95_missing_a_precondition_field_is_not_measured_in_full(gate: Setup, field: str) -> None:
    gate.drop("p95", field)
    code, out, rows = gate.run()
    assert code == 1 and verdicts(rows, "p95") == {"NOT MEASURED"}, out


def test_a_p95_without_the_manifest_in_the_evidence_repository_is_not_measured(gate: Setup) -> None:
    gate.manifest.unlink()
    code, out, rows = gate.run()
    assert code == 1 and verdicts(rows, "p95") == {"NOT MEASURED"}, out


def test_a_p95_on_its_preconditions_is_judged_and_a_slow_one_is_red(gate: Setup) -> None:
    gate.write("p95", {**GREEN_EVIDENCE["p95"], "impact_warm_seconds": 99.0})
    assert_red(gate.run(), "p95", "impact_warm_seconds")


def test_the_manifest_is_the_one_in_the_evidence_repository_not_a_copy_of_the_set(gate: Setup) -> None:
    gate.manifest.write_bytes(MANIFEST + b" ")
    code, out, rows = gate.run()
    assert code == 1 and verdicts(rows, "p95") == {"NOT MEASURED"}, out


def test_admins_bound_by_the_protection_is_red_and_the_checks_are_still_listed(gate: Setup) -> None:
    gate.protection.write_text(json.dumps({**PROTECTION, "enforce_admins": {"enabled": True}}), encoding="utf-8")
    result = gate.run()
    assert_red(result, "branch_protection", "enforce_admins")
    assert "Lint & Type Check, Rust diffctx tests" in result[1]


@pytest.mark.parametrize("name", ["known_red", "known_false_hedges"])
def test_a_row_in_a_d5_list_at_the_sha_is_red(gate: Setup, name: str) -> None:
    sha = commit_lists(gate.repo, **{name: "some/case  # a defect\n"})
    for gate_name, fields in GREEN_EVIDENCE.items():
        gate.write(gate_name, fields, sha=sha)
    for budget in TABLE["scip_oracle"]["budgets"]:
        gate.write_oracle(budget, verdict_lines(), sha=sha)
    for budget in TABLE["holdout"]["budgets"]:
        gate.write_oracle(budget, holdout_lines(), sha=sha, prefix="holdout")
    gate.binary = gate.stand_in_binary(gate.evidence.parent, sha)
    assert_red(gate.run(sha=sha), "d5_lists", name)


def test_every_row_names_where_its_value_was_read(gate: Setup) -> None:
    _, out, rows = gate.run()
    assert rows and all(row[2] for row in rows), out
    assert {row[2] for row in rows if row[0] == "ac5"} == {TABLE["ac5"]["evidence"]}
    assert {row[2] for row in rows if row[0].startswith("scip_oracle[")} == {
        f"oracle-{budget}/report.json" for budget in TABLE["scip_oracle"]["budgets"]
    }


def test_the_table_states_how_many_gates_are_green(gate: Setup) -> None:
    _, out, rows = gate.run()
    total = len({row[0].split("[")[0] for row in rows})
    assert f"{total}/{total} gates green." in out
    (gate.evidence / TABLE["verifier"]["evidence"]).unlink()
    code, out, _ = gate.run()
    assert code == 1 and f"{total - 1}/{total} gates green." in out, out


def test_the_evidence_file_holds_the_rows_the_script_prints(gate: Setup) -> None:
    _, out, _ = gate.run()
    printed = [line for line in out.splitlines() if line.startswith("| ")]
    written = (gate.evidence / f"EVIDENCE_{gate.sha}.md").read_text(encoding="utf-8").splitlines()
    assert printed and all(line in written for line in printed)


def status_call(gate: Setup) -> dict[str, str]:
    (call,) = gate.gh_calls()
    assert call[:2] == ["api", f"repos/{TABLE['branch_protection']['repo']}/statuses/{gate.sha}"], call
    return dict(arg.split("=", 1) for arg in call[2:] if "=" in arg)


def test_no_status_is_set_unless_asked(gate: Setup) -> None:
    gate.run()
    assert gate.gh_calls() == []


def test_all_green_sets_the_status_success_with_a_count_and_the_evidence_digest(gate: Setup) -> None:
    code, out, _ = gate.run(extra=("--publish-status",))
    assert code == 0, out
    fields = status_call(gate)
    digest = hashlib.sha256((gate.evidence / f"EVIDENCE_{gate.sha}.md").read_bytes()).hexdigest()
    assert fields["state"] == "success" and fields["context"] == "release-gate"
    assert re.fullmatch(rf"(\d+)/\1 gates green; evidence sha256 {digest}", fields["description"]), fields
    assert len(fields["description"]) <= 140


def test_a_red_run_sets_the_status_failure_and_leaks_no_value(gate: Setup) -> None:
    gate.write("ac5", {"found": 33, "noise_share": 0.5})
    code, out, _ = gate.run(extra=("--publish-status",))
    assert code == 1, out
    fields = status_call(gate)
    assert fields["state"] == "failure"
    assert re.fullmatch(r"\d+/\d+ gates green; evidence sha256 [0-9a-f]{64}", fields["description"]), fields
    assert not re.match(r"(\d+)/\1 ", fields["description"])


def test_a_gate_not_measured_never_sets_success(gate: Setup) -> None:
    (gate.evidence / TABLE["verifier"]["evidence"]).unlink()
    code, out, _ = gate.run(extra=("--publish-status",))
    assert code == 1, out
    assert status_call(gate)["state"] == "failure"


def test_a_failed_status_call_fails_the_run_even_when_green(gate: Setup) -> None:
    gate.gh.write_text("#!/bin/sh\necho denied >&2\nexit 1\n", encoding="utf-8")
    code, _, _ = gate.run(extra=("--publish-status",))
    assert code == 2


def require_status(gate: Setup) -> subprocess.CompletedProcess[str]:
    command = [str(SCRIPT), "--sha", gate.sha, "--repo", str(gate.repo), "--require-status"]
    return subprocess.run(command, capture_output=True, text=True, check=False, env={**os.environ, **gate.environment})


def ask_status(gate: Setup, statuses: list[dict]) -> tuple[int, str]:
    gate.gh_status.write_text(json.dumps({"statuses": statuses}), encoding="utf-8")
    done = require_status(gate)
    (call,) = gate.gh_calls()
    assert call == ["api", f"repos/{TABLE['branch_protection']['repo']}/commits/{gate.sha}/status"], call
    return done.returncode, done.stdout + done.stderr


def test_the_status_check_passes_only_on_release_gate_success(gate: Setup) -> None:
    code, out = ask_status(gate, [{"context": "ci", "state": "failure"}, {"context": "release-gate", "state": "success"}])
    assert code == 0, out


@pytest.mark.parametrize(
    "statuses",
    [
        [],
        [{"context": "ci", "state": "success"}],
        [{"context": "release-gate", "state": "pending"}],
        [{"context": "release-gate", "state": "failure"}],
        [{"context": "release-gate", "state": "error"}],
    ],
)
def test_the_status_check_refuses_an_absent_or_unsuccessful_gate(gate: Setup, statuses: list[dict]) -> None:
    code, out = ask_status(gate, statuses)
    assert code == 1 and "release-gate" in out, out


def test_the_status_check_refuses_when_github_cannot_be_asked(gate: Setup) -> None:
    gate.gh.write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
    assert require_status(gate).returncode == 2


def steps_of(job: str) -> list[dict]:
    return CD["jobs"][job]["steps"]


def test_the_stable_path_of_cd_requires_the_status_on_the_sha_it_builds_and_a_candidate_skips_it() -> None:
    (step,) = [s for s in steps_of("prepare-version") if "--require-status" in s.get("run", "")]
    assert "scripts/release-gate.sh" in step["run"] and "$RELEASE_SHA" in step["run"]
    assert step["env"]["RELEASE_SHA"] == "${{ github.sha }}"
    assert step["if"] == "steps.kind.outputs.prerelease != 'true' && !inputs.build_only"
    names = [s.get("name") for s in steps_of("prepare-version")]
    assert names.index(step["name"]) > names.index("Classify the version")
    assert names.index(step["name"]) < names.index("Set version in version.py and pyproject.toml")


def needs(job: str) -> set[str]:
    declared = CD["jobs"][job].get("needs", [])
    return {declared} if isinstance(declared, str) else set(declared)


def test_every_job_that_builds_or_publishes_runs_behind_the_gated_job() -> None:
    def behind(job: str, seen: frozenset[str] = frozenset()) -> bool:
        return "prepare-version" in needs(job) or any(behind(n, seen | {job}) for n in needs(job) - seen)

    ungated = [job for job in CD["jobs"] if job not in {"check-credentials", "ci", "prepare-version"} and not behind(job)]
    assert ungated == []
