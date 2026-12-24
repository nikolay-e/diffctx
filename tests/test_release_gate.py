"""The release gate goes red on a known-bad input at every gate, and green only on one all-green input.

Each test runs the real `scripts/release-gate.sh` over a real git repository and an evidence directory it built, and reads the
table the script prints. The one seam is the branch-protection answer, a file named by RELEASE_GATE_PROTECTION_FILE instead of
the `gh` call; the diffctx binary under test is a stand-in executable that prints the provenance a real one would.
"""

import hashlib
import json
import operator
import os
import re
import shutil
import subprocess
import sys
import tomllib
from collections import Counter
from pathlib import Path

import pytest
import yaml

ROOT = Path(__file__).resolve().parent.parent
pytestmark = pytest.mark.skipif(os.name == "nt", reason="the gate is a POSIX bash script")
SCRIPT = ROOT / "scripts" / "release-gate.sh"
TABLE = tomllib.loads((ROOT / "eval" / "oracle" / "release.toml").read_text(encoding="utf-8"))
GATES = tomllib.loads((ROOT / "eval" / "oracle" / "gates.toml").read_text(encoding="utf-8"))
COMPARE = {"_max": operator.le, "_min": operator.ge, "_below": operator.lt}
RESERVED = {
    "evidence",
    "zero_uncapped",
    "tree_version_file",
    "rows_of",
    "budgets",
    "required",
    "zero",
    "names_all",
    "data_among",
    "suites",
    "soft_hedges",
    "reviewed",
    "upper_bound_numerator",
    "manifest",
    "repo",
    "branch",
    "stage",
}
EVIDENCE_GATES = [name for name, spec in TABLE.items() if "evidence" in spec]
OTHER = "d" * 40
VOCABULARY = "crates/diffctx-resolve/src/vocabulary.rs"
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
GO_CELL = {**CELL, "language": "go"}
RUST_CELL = {**CELL, "language": "rust", "relation": "imports"}
DECLARED = '("python", RelationKind::Calls), ("go", RelationKind::Calls), ("rust", RelationKind::Imports)'
TREE_VERSION = "2.0.0rc3"
SMOKE_CHECKS = TABLE["smoke"]["checks"]["names_all"]
JUDGES = TABLE["tier_phrasing"]["judges"]["names_all"]
MANIFEST = b'{"set": "owner5", "repositories": 5}\n'
GREEN_EVIDENCE = {
    "ci": {"jobs": 38, "failed": 0, "unfinished": 0, "required": ["Pre-commit hooks"], "required_unpassed": []},
    "identity_b": {"rc": 0, "passed": 17, "failed": 0, "violations": 0, "remainder": 0},
    "mutations": {"rc": 0, "killed": 11, "survived": 0, "occurrence_survivors": 0, "decide_survivors": 0},
    "ext": {"judged": 12, "strict": 8, "unresolved_false_absences": [], "unanswered": [], "missing_suites": []},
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
    "scip_oracle": {"run": 1, "attempt": 1, "set": "corpus", "scope": "full"},
    "holdout": {"run": 2, "attempt": 1, "set": "seed-3", "first_run": True, "scope": "full", "held_out": True},
    "precise": {
        "cells": [CELL, GO_CELL, RUST_CELL],
        "readme_mismatch": 0,
        "unconditional_absences": 0,
        "phrasing_checks": 4,
    },
    "traceability": {"issues": 120, "unlisted": 0, "unlabelled": 3},
    "doors": {"hook_property_bash3": True, "hook_property_bash5": True, "door_parity_mismatches": 0},
    "channel_parity": {"version": "2.0.0-rc.3", "channels": 7, "mismatched": 0},
    "cache_bitcheck": {"samples": 30, "mismatched": 0},
    "soak": {
        "reviews": 300,
        "apps_reviews": 50,
        "working_days": 5,
        "partial_deadline": 3,
        "partial_deadline_share": 0.01,
        "partial_limit": 3,
        "delivery_breaks": 0,
        "mcp_calls": 5,
        "mcp_failures": 0,
        "mcp_sessions": 2,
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
NEW_FLAT_GATES = [
    "scip_oracle",
    "holdout",
    "precise",
    "traceability",
    "doors",
    "channel_parity",
    "cache_bitcheck",
    "soak",
    "replay",
    "smoke",
    "sonar",
]
PROTECTION = {
    "enforce_admins": {"enabled": False},
    "required_status_checks": {"contexts": ["Lint & Type Check"], "checks": [{"context": "Rust diffctx tests"}]},
}


def oracle_limit(line: str) -> tuple[str, float]:
    """The suffix and the number `gates.toml` holds a required verdict line to."""
    section, name = line.split(".")
    return next((suffix, GATES[section][f"{name}{suffix}"]) for suffix in COMPARE if f"{name}{suffix}" in GATES[section])


def zero_names(gate: str, budget: str) -> list[str]:
    """The lines judged as counts of 0 at `budget`: the table's `zero` and that budget's `zero_<budget>`."""
    return [*TABLE[gate].get("zero", []), *TABLE[gate].get(f"zero_{budget}", [])]


def oracle_lines(gate: str, budget: str = "default", **values: object) -> list[dict]:
    """The `verdict` of one budget's report.json: each required line at its threshold's edge (labelled by its value), the zero lines read."""
    lines = []
    for name in TABLE[gate]["required"]:
        suffix, limit = oracle_limit(name)
        value = values.get(name.split(".")[1], limit)
        status = "pass" if COMPARE[suffix](value, limit) else "fail"
        shown = {"_max": "<=", "_min": ">=", "_below": "<"}[suffix]
        lines.append(
            {"gate": name, "source": "oracle cells", "status": status, "value": value, "limit": f"{shown} {limit}", "detail": ""}
        )
    for name in zero_names(gate, budget):
        value = values.get(name.split(".")[1], 0)
        lines.append({"gate": name, "source": "oracle answers", "status": "read", "value": value, "limit": "read", "detail": ""})
    return lines


def verdict_lines(budget: str = "default", **values: object) -> list[dict]:
    return oracle_lines("scip_oracle", budget, **values)


def holdout_lines(budget: str = "default", **values: object) -> list[dict]:
    return oracle_lines("holdout", budget, **values)


def vocabulary(pairs: str) -> str:
    """A `vocabulary.rs` as rustfmt leaves it: the relation names after the cells, and a later `Self::` match to be ignored."""
    return f"""const TIERS: &[(Tier, &str, &[&str])] = &[];

pub enum RelationKind {{
    Calls,
    Reads,
    Imports,
    PassesAsValue,
}}

impl RelationKind {{
    pub const fn name(self) -> &'static str {{
        match self {{
            Self::Calls => "calls",
            Self::Reads => "reads",
            Self::Imports => "imports",
            Self::PassesAsValue => "passes_as_value",
        }}
    }}

    const fn other(self) -> &'static str {{
        match self {{
            Self::Calls => "not the name",
            _ => "",
        }}
    }}
}}

/// Cells a decision has made `Precise`.
const PRECISE: &[(&str, RelationKind)] = &[{pairs}];
"""


def git(repo: Path, *args: str) -> str:
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")} | {"GIT_CONFIG_GLOBAL": os.devnull}
    done = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, check=True, env=env)
    return done.stdout.strip()


def commit_lists(repo: Path, tree_version: str = TREE_VERSION, precise: str = DECLARED, **rows: str) -> str:
    """One commit holding both D5 list files (a header comment and the given rows, by list name), the version and PRECISE."""
    vocabulary_file = repo / VOCABULARY
    vocabulary_file.parent.mkdir(parents=True, exist_ok=True)
    vocabulary_file.write_text(vocabulary(precise), encoding="utf-8")
    git(repo, "add", VOCABULARY)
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
        self.script = SCRIPT
        self.stderr = ""
        self.repo = root / "repo"
        self.repo.mkdir()
        git(self.repo, "init", "-q", "-b", "main")
        self.sha = commit_lists(self.repo)
        self.evidence = root / "evidence"
        self.evidence.mkdir()
        self.evidence_repo = root / "evidence-repo"
        (self.evidence_repo / "sets").mkdir(parents=True)
        self.manifest = self.evidence_repo / TABLE["p95"]["manifest"]
        self.manifest.write_bytes(MANIFEST)
        self.protection = root / "protection.json"
        self.protection.write_text(json.dumps(PROTECTION), encoding="utf-8")
        self.binary = self.stand_in_binary(root, self.sha)
        self.stamp_everything()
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

    def stamp_everything(self) -> None:
        """Every gate's all-green evidence, recorded on `self.sha`."""
        for name, fields in GREEN_EVIDENCE.items():
            self.write(name, fields)
        for budget in TABLE["scip_oracle"]["budgets"]:
            self.write_oracle(budget, verdict_lines(budget))
        for budget in TABLE["holdout"]["budgets"]:
            self.write_oracle(budget, holdout_lines(budget), prefix="holdout")

    def move_to(self, sha: str) -> None:
        """Judge another commit of the same repository: all the evidence and the binary are re-recorded on it."""
        self.sha = sha
        self.stamp_everything()
        self.binary = self.stand_in_binary(self.evidence.parent, sha)

    def write(self, gate: str, fields: dict, sha: str | None = None) -> None:
        """The gate's evidence; `precise` and `p95` carry what ties them to this repository unless `fields` say otherwise."""
        ties = {
            "precise": {"tier_table_sha": sha or self.sha},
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
        self,
        sha: str | None = None,
        binary: Path | None = None,
        with_binary: bool = True,
        extra: tuple[str, ...] = (),
        with_evidence: bool = True,
    ) -> tuple[int, str, list[tuple[str, ...]]]:
        command = [str(self.script), "--sha", sha or self.sha, "--repo", str(self.repo)]
        if with_evidence:
            command += ["--evidence", str(self.evidence)]
        command += ["--evidence-repo", str(self.evidence_repo)]
        if with_binary:
            command += ["--binary", str(binary or self.binary)]
        command += extra
        done = subprocess.run(command, capture_output=True, text=True, check=False, env={**os.environ, **self.environment})
        self.stderr = done.stderr
        lines = [line for line in done.stdout.splitlines() if line.startswith("| ")]
        return done.returncode, done.stdout, [tuple(c.strip() for c in line.strip("| ").split(" | ")) for line in lines[2:]]


@pytest.fixture
def gate(tmp_path: Path) -> Setup:
    return Setup(tmp_path)


def verdicts(rows: list[tuple[str, ...]], gate: str) -> set[str]:
    return {row[5] for row in rows if row[0] == gate or row[0].startswith(f"{gate}[")}


def blocks(gate: str) -> bool:
    return TABLE[gate.split("[")[0]]["stage"] == "blocks"


BLOCKING = [name for name in TABLE if blocks(name)]


def unread(gate: str) -> str:
    """What a gate with nothing to judge reads as: red when it blocks, not measured otherwise."""
    return "RED" if blocks(gate) else "NOT MEASURED"


def assert_lacks(result: tuple[int, str, list[tuple[str, ...]]], gate: str, lacks: str) -> None:
    code, out, rows = result
    assert code == (1 if blocks(gate) else 0), out
    mine = [row for row in rows if (row[0] == gate or row[0].startswith(f"{gate}[")) and lacks in row[3]]
    assert mine and {row[5] for row in mine} == {unread(gate)}, out


def assert_red(result: tuple[int, str, list[tuple[str, ...]]], gate: str, check: str | None = None) -> None:
    code, out, rows = result
    assert code == (1 if blocks(gate) else 0), out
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
@pytest.mark.parametrize("name", ["false_fold", "incomplete_complete"])
def test_one_false_absence_fold_or_complete_is_red_at_every_budget(gate: Setup, budget: str, name: str) -> None:
    gate.write_oracle(budget, verdict_lines(budget, **{name: 1}))
    assert_red(gate.run(), f"scip_oracle[{budget}]", f"safety.{name}")


def test_an_oracle_line_without_the_pass_status_is_not_measured(gate: Setup) -> None:
    lines = verdict_lines("uncapped")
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
    assert_lacks(gate.run(), name, "another commit")


@pytest.mark.parametrize("budget", TABLE["scip_oracle"]["budgets"])
def test_an_oracle_run_of_another_commit_is_refused(gate: Setup, budget: str) -> None:
    gate.write_oracle(budget, verdict_lines(budget), sha=OTHER)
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


@pytest.mark.parametrize(
    ("field", "listed"),
    [
        ("unresolved_false_absences", "pycg a/b: main -> main.f"),
        ("unanswered", "pycg a/b: main -> main.f"),
        ("missing_suites", "pycg"),
    ],
)
def test_one_edge_or_suite_listed_by_the_external_corpus_is_red(gate: Setup, field: str, listed: str) -> None:
    _, out, rows = gate.run()
    assert verdicts(rows, "ext") == {"GREEN"}, out
    gate.write("ext", {**GREEN_EVIDENCE["ext"], field: [listed]})
    assert_red(gate.run(), "ext", field)


def test_a_ci_run_whose_required_check_did_not_succeed_is_red_however_many_jobs_were_green(gate: Setup) -> None:
    gate.write("ci", {**GREEN_EVIDENCE["ci"], "required_unpassed": ["Lint & Type Check"], "skipped": 9})
    assert_red(gate.run(), "ci", "required_unpassed")


def test_a_ci_run_whose_required_checks_are_unknown_is_not_a_pass(gate: Setup) -> None:
    gate.drop("ci", "required_unpassed")
    code, out, rows = gate.run()
    assert code == 1, out
    assert any(row[0] == "ci" and row[1] == "required_unpassed" and row[5] == "NOT MEASURED" for row in rows), out


def test_a_gate_with_no_evidence_file_is_red_when_it_blocks_and_not_measured_otherwise(gate: Setup) -> None:
    for name in EVIDENCE_GATES:
        (gate.evidence / TABLE[name]["evidence"]).unlink()
    for budget in TABLE["holdout"]["budgets"]:
        shutil.rmtree(gate.evidence / f"holdout-{budget}")
        shutil.rmtree(gate.evidence / f"oracle-{budget}")
    code, out, rows = gate.run()
    assert code == 1, out
    for name in EVIDENCE_GATES:
        assert verdicts(rows, name) == {unread(name)}, name
        assert any("missing" in row[3] for row in rows if row[0] == name), name


def test_a_missing_oracle_run_or_binary_or_protection_is_red(gate: Setup) -> None:
    for budget in TABLE["scip_oracle"]["budgets"]:
        (gate.evidence / f"oracle-{budget}" / "report.json").unlink()
        (gate.evidence / f"holdout-{budget}" / "report.json").unlink()
    (gate.evidence / TABLE["scip_oracle"]["evidence"]).unlink()
    gate.protection.write_text("{}", encoding="utf-8")
    code, out, rows = gate.run(with_binary=False)
    assert code == 1, out
    for budget in TABLE["holdout"]["budgets"]:
        assert verdicts(rows, f"holdout[{budget}]") == {"RED"}, budget
    for name, lacks in (("scip_oracle", "missing"), ("binary", "missing"), ("branch_protection", "empty")):
        assert verdicts(rows, name) == {"RED"}, name
        assert all(lacks in row[3] for row in rows if row[0].split("[")[0] == name), name


@pytest.mark.parametrize("name", ["ci", "smoke"])
@pytest.mark.parametrize("content", ["", " \n", None], ids=["no-bytes", "blank", "sha-alone"])
def test_a_file_with_no_reading_is_empty(gate: Setup, name: str, content: str | None) -> None:
    path = gate.evidence / TABLE[name]["evidence"]
    path.write_text(json.dumps({"sha": gate.sha}) if content is None else content, encoding="utf-8")
    assert_lacks(gate.run(), name, "empty")


@pytest.mark.parametrize(("name", "field"), [("ext", "judged"), ("determinism", "cells")])
def test_a_set_with_nothing_in_it_is_empty(gate: Setup, name: str, field: str) -> None:
    gate.write(name, {**GREEN_EVIDENCE[name], field: 0})
    assert_lacks(gate.run(), name, "empty")


@pytest.mark.parametrize("name", ["scip_oracle", "holdout"])
def test_an_oracle_report_with_no_line_is_empty(gate: Setup, name: str) -> None:
    gate.write_oracle("default", [], prefix=PREFIX[name])
    assert_lacks(gate.run(), f"{name}[default]", "empty")


def field_of(key: str) -> str:
    return next((key.removesuffix(s) for s in SUFFIXES if key.endswith(s)), key)


def only_reading(name: str, field: str) -> bool:
    """Without the one field a gate's evidence holds, the file has no reading: it is empty."""
    return set(GREEN_EVIDENCE[name]) == {field}


CHECKED_FIELDS = [(name, field_of(key)) for name in GREEN_EVIDENCE for key in TABLE[name] if key not in RESERVED]


@pytest.mark.parametrize(("name", "field"), [(n, f) for n, f in CHECKED_FIELDS if f in GREEN_EVIDENCE[n]])
def test_a_field_the_evidence_lacks_is_not_measured_not_a_pass(gate: Setup, name: str, field: str) -> None:
    gate.drop(name, field)
    if only_reading(name, field):
        assert_lacks(gate.run(), name, "empty")
        return
    code, out, rows = gate.run()
    assert code == (1 if blocks(name) else 0), out
    assert any(row[0] == name and row[1] == field and row[5] == "NOT MEASURED" for row in rows), out


def test_a_vacuous_run_with_no_probes_is_not_a_pass(gate: Setup) -> None:
    gate.write("dyn", {**GREEN_EVIDENCE["dyn"], "probes": 0})
    result = gate.run()
    assert_lacks(result, "dyn", "empty")
    assert field_verdicts(result[2], "dyn", "probes") == [unread("dyn")]


def violating(key: str, limit: object) -> object:
    """The nearest value that breaks `<field><suffix> = limit`."""
    if key.endswith("_max"):
        return limit + 1
    if key.endswith("_min"):
        return limit - 0.01 if isinstance(limit, float) else limit - 1
    if isinstance(limit, bool):
        return not limit
    return "BROKEN" if isinstance(limit, str) else limit + 1


def emptied(key: str, limit: object) -> bool:
    """One step under a floor of 1 is a count of 0, which the judge reads as nothing to judge."""
    return key.endswith("_min") and isinstance(limit, int) and limit > 0 and violating(key, limit) == 0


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
    result = gate.run()
    if emptied(key, limit):
        assert_lacks(result, name, "empty")
        assert field_verdicts(result[2], name, field) == [unread(name)]
    else:
        assert_red(result, name, field)


def test_a_new_gate_on_its_thresholds_is_green(gate: Setup) -> None:
    code, out, rows = gate.run()
    assert code == 0, out
    for name in [*NEW_FLAT_GATES, "holdout", "precise", "p95", "tier_phrasing"]:
        assert verdicts(rows, name) == {"GREEN"}, name


def test_a_soak_without_its_per_repo_table_is_not_measured(gate: Setup) -> None:
    gate.drop("soak", "per_repo")
    code, out, rows = gate.run()
    assert code == 1 and [r[5] for r in rows if r[0] == "soak" and r[1] == "per_repo"] == ["NOT MEASURED"], out


HOLDOUT_LINES = [*TABLE["holdout"]["required"], *TABLE["holdout"]["zero"]]


@pytest.mark.parametrize("budget", TABLE["holdout"]["budgets"])
@pytest.mark.parametrize("name", HOLDOUT_LINES)
def test_one_loss_on_the_holdout_is_red_at_every_budget(gate: Setup, budget: str, name: str) -> None:
    gate.write_oracle(budget, holdout_lines(budget, **{name.split(".")[1]: 1}), prefix="holdout")
    assert_red(gate.run(), f"holdout[{budget}]", name)


@pytest.mark.parametrize("name", HOLDOUT_LINES)
def test_a_holdout_line_that_is_missing_or_undecided_is_not_measured(gate: Setup, name: str) -> None:
    lines = [line for line in holdout_lines() if line["gate"] != name]
    gate.write_oracle("default", lines, prefix="holdout")
    code, out, rows = gate.run()
    assert code == 1 and any(r[0] == "holdout[default]" and r[1] == name and r[5] == "NOT MEASURED" for r in rows), out
    undecided = [
        {**line, "status": "not decided: no fresh mark", "value": None} for line in holdout_lines() if line["gate"] == name
    ]
    gate.write_oracle("default", [line for line in holdout_lines() if line["gate"] != name] + undecided, prefix="holdout")
    code, out, rows = gate.run()
    assert code == 1 and any(r[0] == "holdout[default]" and r[1] == name and r[5] == "NOT MEASURED" for r in rows), out


def test_a_holdout_asks_the_uncapped_budget_for_every_definition(gate: Setup) -> None:
    name = "safety.missing_uncapped"
    gate.write_oracle("uncapped", holdout_lines("uncapped", missing_uncapped=1), prefix="holdout")
    assert_red(gate.run(), "holdout[uncapped]", name)
    gate.write_oracle("uncapped", [line for line in holdout_lines("uncapped") if line["gate"] != name], prefix="holdout")
    code, out, rows = gate.run()
    assert code == 1 and any(r[0] == "holdout[uncapped]" and r[1] == name and r[5] == "NOT MEASURED" for r in rows), out


def test_a_seed_set_measured_before_is_not_a_holdout(gate: Setup) -> None:
    gate.write("holdout", {**GREEN_EVIDENCE["holdout"], "first_run": False})
    assert_red(gate.run(), "holdout", "first_run")


@pytest.mark.parametrize("budget", TABLE["holdout"]["budgets"])
def test_a_holdout_run_of_another_commit_is_refused(gate: Setup, budget: str) -> None:
    gate.write_oracle(budget, holdout_lines(budget), sha=OTHER, prefix="holdout")
    assert_red(gate.run(), f"holdout[{budget}]", "sha")


def test_a_failing_line_of_another_oracle_gate_does_not_fail_the_holdout(gate: Setup) -> None:
    extra = {"gate": "ac5.noise", "source": "head", "status": "fail", "value": 0.95}
    gate.write_oracle("default", [*holdout_lines(), extra], prefix="holdout")
    code, out, rows = gate.run()
    assert code == 0, out
    assert verdicts(rows, "holdout") == {"GREEN"}


PREFIX = {"scip_oracle": "oracle", "holdout": "holdout"}
ZERO_BUDGETS = [
    (name, line, budget)
    for name, spec in TABLE.items()
    for budget in spec.get("budgets", [])
    for line in zero_names(name, budget)
]
SILENT_LOSS = [(name, line, budget) for name, line, budget in ZERO_BUDGETS if line.endswith(".silent_loss")]


def zero_lines(name: str, line: str, budget: str, replace: dict | None) -> list[dict]:
    """The budget's passing lines with `line` replaced by `replace` merged over it, or dropped when `replace` is None."""
    lines = oracle_lines(name, budget)
    return [
        {**item, **replace} if item["gate"] == line else item for item in lines if replace is not None or item["gate"] != line
    ]


def line_rows(rows: list[tuple[str, ...]], name: str, budget: str, line: str) -> list[tuple[str, str]]:
    return [(r[1], r[5]) for r in rows if r[0] == f"{name}[{budget}]" and r[1] == line]


@pytest.mark.parametrize(("name", "line", "budget"), ZERO_BUDGETS)
@pytest.mark.parametrize("label", ["read", "pass", "fail", "not decided", ""])
@pytest.mark.parametrize("value", [1, 2.5])
def test_a_positive_zero_line_is_red_at_each_budget_whatever_its_label(
    gate: Setup, name: str, line: str, budget: str, label: str, value: float
) -> None:
    gate.write_oracle(budget, zero_lines(name, line, budget, {"status": label, "value": value}), prefix=PREFIX[name])
    code, out, rows = gate.run()
    assert code == 1, out
    assert line_rows(rows, name, budget, line) == [(line, "RED")], out
    other = next(b for b in TABLE[name]["budgets"] if b != budget)
    assert {r[5] for r in rows if r[0] == f"{name}[{other}]"} == {"GREEN"}, out


@pytest.mark.parametrize(("name", "line", "budget"), ZERO_BUDGETS)
@pytest.mark.parametrize("label", ["read", "pass", "fail"])
def test_a_zero_line_of_value_0_is_green_whatever_its_label(gate: Setup, name: str, line: str, budget: str, label: str) -> None:
    gate.write_oracle(budget, zero_lines(name, line, budget, {"status": label, "value": 0}), prefix=PREFIX[name])
    code, out, _ = gate.run()
    assert code == 0, out


@pytest.mark.parametrize(("name", "line", "budget"), ZERO_BUDGETS)
@pytest.mark.parametrize("label", ["unverified", "not decided: no fresh mark"])
def test_a_zero_the_report_does_not_stand_behind_is_not_a_pass(
    gate: Setup, name: str, line: str, budget: str, label: str
) -> None:
    gate.write_oracle(budget, zero_lines(name, line, budget, {"status": label, "value": 0}), prefix=PREFIX[name])
    code, out, rows = gate.run()
    assert code == 1, out
    assert line_rows(rows, name, budget, line) == [(line, "NOT MEASURED")], out


UNMEASURED_VALUES = [None, True, False, "0", "", [0], {"n": 0}, float("nan")]


@pytest.mark.parametrize(("name", "line", "budget"), ZERO_BUDGETS)
@pytest.mark.parametrize("value", UNMEASURED_VALUES, ids=repr)
def test_a_zero_line_whose_value_is_no_number_is_not_measured(
    gate: Setup, name: str, line: str, budget: str, value: object
) -> None:
    gate.write_oracle(budget, zero_lines(name, line, budget, {"status": "pass", "value": value}), prefix=PREFIX[name])
    code, out, rows = gate.run()
    assert code == 1, out
    assert line_rows(rows, name, budget, line) == [(line, "NOT MEASURED")], out


@pytest.mark.parametrize(("name", "line", "budget"), ZERO_BUDGETS)
@pytest.mark.parametrize("bare", [{}, {"status": "pass"}, {"status": "pass", "limit": "== 0", "source": "x"}])
def test_a_zero_line_without_a_value_does_not_crash_and_is_not_measured(
    gate: Setup, name: str, line: str, budget: str, bare: dict
) -> None:
    lines = [item for item in oracle_lines(name, budget) if item["gate"] != line] + [{"gate": line, **bare}]
    gate.write_oracle(budget, lines, prefix=PREFIX[name])
    code, out, rows = gate.run()
    assert code == 1, out
    assert line_rows(rows, name, budget, line) == [(line, "NOT MEASURED")], out


@pytest.mark.parametrize(("name", "line", "budget"), ZERO_BUDGETS)
def test_a_zero_line_with_a_value_and_no_other_field_is_green(gate: Setup, name: str, line: str, budget: str) -> None:
    lines = [item for item in oracle_lines(name, budget) if item["gate"] != line] + [{"gate": line, "value": 0}]
    gate.write_oracle(budget, lines, prefix=PREFIX[name])
    code, out, _ = gate.run()
    assert code == 0, out


@pytest.mark.parametrize(("name", "line", "budget"), ZERO_BUDGETS)
def test_a_report_without_the_zero_line_is_not_measured(gate: Setup, name: str, line: str, budget: str) -> None:
    gate.write_oracle(budget, zero_lines(name, line, budget, None), prefix=PREFIX[name])
    code, out, rows = gate.run()
    assert code == 1, out
    assert line_rows(rows, name, budget, line) == [(line, "NOT MEASURED")], out


@pytest.mark.parametrize("name", PREFIX)
def test_a_verdict_line_of_no_known_shape_does_not_crash_the_judge(gate: Setup, name: str) -> None:
    gate.write_oracle("default", [*oracle_lines(name), {}, {"status": "fail"}, "text", 7], prefix=PREFIX[name])
    code, out, rows = gate.run()
    assert code in (0, 1) and any(r[0] == f"{name}[default]" for r in rows), out


def test_a_zero_line_is_judged_by_its_value_when_the_report_repeats_it(gate: Setup) -> None:
    line = TABLE["scip_oracle"]["zero"][0]
    twice = [*oracle_lines("scip_oracle"), {"gate": line, "status": "pass", "value": 1}]
    gate.write_oracle("default", twice)
    assert_red(gate.run(), "scip_oracle[default]", line)


@pytest.mark.parametrize("name", PREFIX)
def test_measured_zeros_turn_only_their_own_row_green_and_the_gate_stays_red(gate: Setup, name: str) -> None:
    for budget in TABLE[name]["budgets"]:
        zeros = [item for item in oracle_lines(name, budget) if item["gate"] in zero_names(name, budget)]
        gate.write_oracle(budget, zeros, prefix=PREFIX[name])
    code, out, rows = gate.run()
    assert code == 1, out
    for budget in TABLE[name]["budgets"]:
        mine = {r[1]: r[5] for r in rows if r[0] == f"{name}[{budget}]"}
        assert {mine[line] for line in zero_names(name, budget)} == {"GREEN"}, out
        assert {mine[line] for line in TABLE[name]["required"]} == {"NOT MEASURED"}, out
    assert any(r[0].split("[")[0] == name and r[5] != "GREEN" for r in rows)


def test_missing_uncapped_is_asked_of_the_uncapped_budget_alone() -> None:
    assert TABLE["scip_oracle"]["zero_uncapped"] == ["safety.missing_uncapped"]
    asked = [(name, budget) for name, line, budget in ZERO_BUDGETS if line == "safety.missing_uncapped"]
    assert asked == [("scip_oracle", "uncapped"), ("holdout", "uncapped")]


def test_a_default_budget_report_without_missing_uncapped_is_green(gate: Setup) -> None:
    assert all(item["gate"] != "safety.missing_uncapped" for item in verdict_lines("default"))
    assert gate.run()[0] == 0


@pytest.mark.parametrize(("name", "line", "budget"), SILENT_LOSS)
def test_silent_loss_flipped_from_0_to_1_in_one_budget_is_refused_and_named(
    gate: Setup, name: str, line: str, budget: str
) -> None:
    gate.write_oracle(budget, zero_lines(name, line, budget, {"value": 1}), prefix=PREFIX[name])
    code, out, rows = gate.run()
    assert code == 1 and "NOT GREEN" in out, out
    red = [(r[0], r[1]) for r in rows if r[5] == "RED"]
    assert red == [(f"{name}[{budget}]", line)], out
    assert [r[3] for r in rows if (r[0], r[1]) == red[0]] == ["oracle answers: 1 (1 failing)"], out


@pytest.mark.parametrize("budget", TABLE["scip_oracle"]["budgets"])
def test_a_silent_loss_the_report_only_read_refuses_the_oracle_gate_and_names_the_line(gate: Setup, budget: str) -> None:
    """The shape of a published report: one click answer lost silently, the line status `read`, so no line failed."""
    line = {
        "gate": "safety.silent_loss",
        "source": "oracle answers",
        "status": "read",
        "value": 1,
        "limit": "every row read",
        "detail": "1 row listed",
    }
    lines = [item for item in oracle_lines("scip_oracle", budget) if item["gate"] != line["gate"]] + [line]
    assert not any(item["status"] == "fail" for item in lines)
    gate.write_oracle(budget, lines)
    code, out, rows = gate.run()
    assert code == 1 and "NOT GREEN" in out, out
    assert [(r[0], r[1], r[3], r[5]) for r in rows if r[5] != "GREEN"] == [
        (f"scip_oracle[{budget}]", "safety.silent_loss", "oracle answers: 1 (1 failing)", "RED")
    ], out
    assert f"| scip_oracle[{budget}] | safety.silent_loss |" in out, out


def test_the_ordinary_oracle_is_the_full_corpus_not_a_fast_run_or_a_seed_set(gate: Setup) -> None:
    for fields in ({"scope": "fast"}, {"set": "seed-3"}, {"set": "seed-3", "scope": "fast"}):
        gate.write("scip_oracle", {**GREEN_EVIDENCE["scip_oracle"], **fields})
        assert_red(gate.run(), "scip_oracle", next(iter(fields)))


@pytest.mark.parametrize("fields", [{"scope": "fast"}, {"held_out": False}, {"set": "corpus", "held_out": False}])
def test_a_holdout_that_is_a_fast_run_or_a_set_nobody_held_out_is_red(gate: Setup, fields: dict) -> None:
    gate.write("holdout", {**GREEN_EVIDENCE["holdout"], **fields})
    assert_red(gate.run(), "holdout", next(k for k in fields if k != "set"))


@pytest.mark.parametrize("field", ["scope", "set", "held_out"])
def test_an_oracle_evidence_without_its_scope_or_set_is_not_measured(gate: Setup, field: str) -> None:
    for name in ("scip_oracle", "holdout"):
        if field in GREEN_EVIDENCE[name]:
            gate.write(name, GREEN_EVIDENCE[name])
            gate.drop(name, field)
            code, out, rows = gate.run()
            assert code == 1 and [r[5] for r in rows if r[0] == name and r[1] == field] == ["NOT MEASURED"], (name, out)


@pytest.mark.parametrize(
    ("fields", "check", "verdict"),
    [
        ({}, "mcp_calls", "GREEN"),
        ({"mcp_failures": 1}, "mcp_failures", "RED"),
        ({"mcp_calls": 5, "mcp_failures": 0}, "mcp_failures", "GREEN"),
        ({"mcp_calls": 0, "mcp_failures": 0}, "mcp_calls", "RED"),
    ],
)
def test_the_mcp_row_needs_calls_and_no_failure(gate: Setup, fields: dict, check: str, verdict: str) -> None:
    gate.write("soak", {**GREEN_EVIDENCE["soak"], **fields})
    code, out, rows = gate.run()
    assert [r[5] for r in rows if r[0] == "soak" and r[1] == check] == [verdict], out
    assert code == (0 if verdict == "GREEN" else 1), out


def test_a_soak_with_no_mcp_data_is_not_measured_not_a_pass(gate: Setup) -> None:
    gate.drop("soak", "mcp_calls", "mcp_failures", "mcp_sessions")
    code, out, rows = gate.run()
    assert code == 1, out
    assert sorted((r[1], r[5]) for r in rows if r[0] == "soak" and r[1].startswith("mcp_")) == [
        ("mcp_calls", "NOT MEASURED"),
        ("mcp_failures", "NOT MEASURED"),
    ]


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
    bad = {**GO_CELL, field: violating(key, limit)}
    if field == "n":
        bad["upper_bound"] = 3 / bad["n"]
    reds = [row for row in cell_rows(gate, [CELL, bad, RUST_CELL]) if row[5] != "GREEN"]
    assert [(row[1], row[5]) for row in reds] == [(f"go/calls {field}", "RED")]


@pytest.mark.parametrize("field", [key for key in CELL if key not in ("language", "relation")])
def test_a_precise_cell_missing_a_field_is_not_measured(gate: Setup, field: str) -> None:
    cell = {k: v for k, v in CELL.items() if k != field}
    bad = [row for row in cell_rows(gate, [CELL, {**cell, "language": "go"}, RUST_CELL]) if row[5] != "GREEN"]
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


def test_a_precise_cell_that_is_no_object_is_red(gate: Setup) -> None:
    gate.write("precise", {**GREEN_EVIDENCE["precise"], "cells": [CELL, GO_CELL, RUST_CELL, "python/calls"]})
    assert_red(gate.run(), "precise", "cells[3]")


def test_a_readme_that_disagrees_with_the_precise_cells_is_red(gate: Setup) -> None:
    gate.write("precise", {**GREEN_EVIDENCE["precise"], "readme_mismatch": 1})
    assert_red(gate.run(), "precise", "readme_mismatch")


def precise_rows(gate: Setup, fields: dict) -> list[tuple[str, ...]]:
    gate.write("precise", {**GREEN_EVIDENCE["precise"], **fields})
    code, out, rows = gate.run()
    mine = [row for row in rows if row[0] == "precise"]
    assert code == (0 if all(row[5] == "GREEN" for row in rows) else 1), out
    return mine


def declare(gate: Setup, pairs: str) -> None:
    """Judge a new commit whose `PRECISE` is `pairs`."""
    gate.move_to(commit_lists(gate.repo, precise=pairs))


def test_an_empty_precise_set_needs_no_cell_and_is_green_when_the_counts_hold(gate: Setup) -> None:
    declare(gate, "")
    rows = precise_rows(gate, {"cells": []})
    assert {row[5] for row in rows} == {"GREEN"}, rows


def test_an_empty_precise_set_with_one_unconditional_absence_is_red(gate: Setup) -> None:
    declare(gate, "")
    rows = precise_rows(gate, {"cells": [], "unconditional_absences": 1})
    assert [(row[1], row[5]) for row in rows if row[5] != "GREEN"] == [("unconditional_absences", "RED")]


@pytest.mark.parametrize("missing", [("go", "calls"), ("rust", "imports"), ("python", "calls")])
def test_a_declared_cell_missing_from_the_report_is_red_and_named(gate: Setup, missing: tuple[str, str]) -> None:
    kept = [c for c in GREEN_EVIDENCE["precise"]["cells"] if (c["language"], c["relation"]) != missing]
    rows = precise_rows(gate, {"cells": kept})
    assert [(row[1], row[5]) for row in rows if row[5] != "GREEN"] == [("/".join(missing), "RED")]


def test_every_declared_cell_missing_is_red_with_no_cells_at_all(gate: Setup) -> None:
    rows = precise_rows(gate, {"cells": []})
    assert sorted(row[1] for row in rows if row[5] == "RED") == ["go/calls", "python/calls", "rust/imports"]


def test_a_cell_nobody_declared_is_not_judged(gate: Setup) -> None:
    rogue = {**CELL, "language": "java", "false": 4, "n": 3, "recall": 0.1, "data": ["visible"]}
    rows = precise_rows(gate, {"cells": [*GREEN_EVIDENCE["precise"]["cells"], rogue]})
    assert {row[5] for row in rows} == {"GREEN"}, rows


def test_a_relation_is_declared_under_the_name_the_vocabulary_prints(gate: Setup) -> None:
    declare(gate, '("js", RelationKind::PassesAsValue)')
    cell = {**CELL, "language": "js", "relation": "passes_as_value"}
    assert {row[5] for row in precise_rows(gate, {"cells": [cell]})} == {"GREEN"}
    spelled = {**cell, "relation": "PassesAsValue"}
    assert [(row[1], row[5]) for row in precise_rows(gate, {"cells": [spelled]}) if row[5] == "RED"] == [
        ("js/passes_as_value", "RED")
    ]


def test_a_cell_declared_in_a_comment_or_a_later_match_is_not_declared(gate: Setup) -> None:
    declare(gate, '\n    // ("go", RelationKind::Calls),\n    ("python", RelationKind::Calls),\n')
    assert {row[5] for row in precise_rows(gate, {"cells": [CELL]})} == {"GREEN"}


@pytest.mark.parametrize("pairs", ["precise_cells()", '("go", RelationKind::Nothing)', '("go" RelationKind::Calls)'])
def test_a_precise_const_the_judge_cannot_parse_is_not_measured_never_empty(gate: Setup, pairs: str) -> None:
    declare(gate, pairs)
    rows = precise_rows(gate, {"cells": []})
    assert [(row[1], row[5]) for row in rows if row[5] != "GREEN"] == [("PRECISE", "NOT MEASURED")], rows


def test_a_vocabulary_without_the_const_or_the_file_is_not_measured(gate: Setup) -> None:
    (gate.repo / VOCABULARY).write_text("pub enum RelationKind {}\n", encoding="utf-8")
    git(gate.repo, "add", VOCABULARY)
    git(gate.repo, "-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "no const")
    gate.move_to(git(gate.repo, "rev-parse", "HEAD"))
    assert ("PRECISE", "NOT MEASURED") in [(row[1], row[5]) for row in precise_rows(gate, {"cells": []})]
    git(gate.repo, "rm", "-q", VOCABULARY)
    git(gate.repo, "-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "no file")
    gate.move_to(git(gate.repo, "rev-parse", "HEAD"))
    assert ("PRECISE", "NOT MEASURED") in [(row[1], row[5]) for row in precise_rows(gate, {"cells": []})]


def test_the_declared_set_is_read_at_the_judged_commit_not_the_checkout(gate: Setup) -> None:
    judged = gate.sha
    commit_lists(gate.repo, precise="")
    gate.move_to(judged)
    assert {row[5] for row in precise_rows(gate, {})} == {"GREEN"}
    assert [row[1] for row in precise_rows(gate, {"cells": []}) if row[5] == "RED"] == [
        "go/calls",
        "python/calls",
        "rust/imports",
    ]


def tier_row(gate: Setup) -> str:
    code, out, rows = gate.run()
    (row,) = [r for r in rows if r[0] == "precise" and r[1] == "tier_table_sha"]
    assert code == (0 if row[5] == "GREEN" else 1), out
    return row[5]


def test_the_tier_table_sha_is_the_judged_commit(gate: Setup) -> None:
    assert tier_row(gate) == "GREEN"
    gate.write("precise", {**GREEN_EVIDENCE["precise"], "tier_table_sha": OTHER})
    assert tier_row(gate) == "RED"


def test_a_tier_table_of_an_earlier_commit_is_red(gate: Setup) -> None:
    earlier = gate.sha
    gate.move_to(commit_lists(gate.repo, tree_version="9.9.9"))
    gate.write("precise", {**GREEN_EVIDENCE["precise"], "tier_table_sha": earlier})
    assert tier_row(gate) == "RED"


def test_a_precise_evidence_without_its_tier_table_sha_is_not_measured(gate: Setup) -> None:
    gate.drop("precise", "tier_table_sha")
    assert tier_row(gate) == "NOT MEASURED"


@pytest.mark.parametrize("name", ["smoke", "tier_phrasing"])
def test_a_named_check_that_is_absent_is_not_measured(gate: Setup, name: str) -> None:
    field, names = ("checks", SMOKE_CHECKS) if name == "smoke" else ("judges", JUDGES)
    for gone in names:
        kept = [item for item in GREEN_EVIDENCE[name][field] if item["name"] != gone]
        gate.write(name, {**GREEN_EVIDENCE[name], field: kept})
        code, out, rows = gate.run()
        assert code == (1 if blocks(name) else 0), out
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
        assert code == (1 if blocks(name) else 0) and [r[5] for r in rows if r[0] == name and r[1] == f"{failed} passed"] == [
            "NOT MEASURED"
        ], out


def test_a_smoke_that_says_passed_while_a_check_failed_is_red_on_the_check(gate: Setup) -> None:
    items = [{**c, "passed": c["name"] != "mcp_call"} for c in GREEN_EVIDENCE["smoke"]["checks"]]
    gate.write("smoke", {**GREEN_EVIDENCE["smoke"], "checks": items, "passed": True})
    assert_red(gate.run(), "smoke", "mcp_call passed")


TREE_GATES = [name for name, spec in TABLE.items() if "tree_version_file" in spec]


def version_rows(rows: list[tuple[str, ...]], name: str) -> list[str]:
    return [r[5] for r in rows if r[0] == name and r[1] == "version"]


def test_the_gates_that_read_the_trees_version_are_smoke_and_channel_parity() -> None:
    assert sorted(TREE_GATES) == ["channel_parity", "smoke"]


@pytest.mark.parametrize("name", TREE_GATES)
def test_evidence_of_the_version_the_tree_carries_is_green_in_either_spelling(gate: Setup, name: str) -> None:
    for spelling in ("2.0.0-rc.3", TREE_VERSION):
        gate.write(name, {**GREEN_EVIDENCE[name], "version": spelling})
        assert version_rows(gate.run()[2], name) == ["GREEN"], spelling


@pytest.mark.parametrize("name", TREE_GATES)
def test_evidence_of_a_version_other_than_the_trees_is_red(gate: Setup, name: str) -> None:
    gate.move_to(commit_lists(gate.repo, tree_version="2.0.0rc4"))
    code, out, rows = gate.run()
    assert code == (1 if blocks(name) else 0) and version_rows(rows, name) == ["RED"], out


@pytest.mark.parametrize("name", TREE_GATES)
def test_evidence_without_a_version_or_a_tree_without_one_is_not_measured(gate: Setup, tmp_path: Path, name: str) -> None:
    gate.drop(name, "version")
    code, out, rows = gate.run()
    assert code == (1 if blocks(name) else 0) and version_rows(rows, name) == ["NOT MEASURED"], out
    bare = tmp_path / "bare"
    bare.mkdir()
    git(bare, "init", "-q", "-b", "main")
    git(bare, "-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "--allow-empty", "-m", "no version")
    sha = git(bare, "rev-parse", "HEAD")
    gate.write(name, GREEN_EVIDENCE[name], sha=sha)
    code, out, rows = gate.run(sha=sha, extra=("--repo", str(bare)))
    assert version_rows(rows, name) == ["NOT MEASURED"], out


def test_a_smoke_of_another_commit_is_refused(gate: Setup) -> None:
    gate.write("smoke", GREEN_EVIDENCE["smoke"], sha=OTHER)
    assert_lacks(gate.run(), "smoke", "another commit")


P95_PRECONDITIONS = [
    ("another set", {"set": "all"}),
    ("a stale manifest", {"set_manifest_sha256": "0" * 64}),
    ("a cold second run", {"cache_hit_share_second_run": 0.89}),
]


@pytest.mark.parametrize(("what", "fields"), P95_PRECONDITIONS)
def test_a_p95_off_its_preconditions_is_not_measured_however_fast(gate: Setup, what: str, fields: dict) -> None:
    gate.write("p95", {**GREEN_EVIDENCE["p95"], **fields, "impact_warm_seconds": 99.0})
    code, out, rows = gate.run()
    assert code == (1 if blocks("p95") else 0) and verdicts(rows, "p95") == {"NOT MEASURED"}, (what, out)


@pytest.mark.parametrize("field", ["set", "set_manifest_sha256", "cache_hit_share_second_run"])
def test_a_p95_missing_a_precondition_field_is_not_measured_in_full(gate: Setup, field: str) -> None:
    gate.drop("p95", field)
    code, out, rows = gate.run()
    assert code == (1 if blocks("p95") else 0) and verdicts(rows, "p95") == {"NOT MEASURED"}, out


def test_a_p95_without_the_manifest_in_the_evidence_repository_is_not_measured(gate: Setup) -> None:
    gate.manifest.unlink()
    code, out, rows = gate.run()
    assert code == (1 if blocks("p95") else 0) and verdicts(rows, "p95") == {"NOT MEASURED"}, out


def test_a_p95_on_its_preconditions_is_judged_and_a_slow_one_is_red(gate: Setup) -> None:
    gate.write("p95", {**GREEN_EVIDENCE["p95"], "impact_warm_seconds": 99.0})
    assert_red(gate.run(), "p95", "impact_warm_seconds")


def test_the_manifest_is_the_one_in_the_evidence_repository_not_a_copy_of_the_set(gate: Setup) -> None:
    gate.manifest.write_bytes(MANIFEST + b" ")
    code, out, rows = gate.run()
    assert code == (1 if blocks("p95") else 0) and verdicts(rows, "p95") == {"NOT MEASURED"}, out


def test_admins_bound_by_the_protection_is_red_and_the_checks_are_still_listed(gate: Setup) -> None:
    gate.protection.write_text(json.dumps({**PROTECTION, "enforce_admins": {"enabled": True}}), encoding="utf-8")
    result = gate.run()
    assert_red(result, "branch_protection", "enforce_admins")
    assert "Lint & Type Check, Rust diffctx tests" in result[1]


@pytest.mark.parametrize("name", ["known_red", "known_false_hedges"])
def test_a_row_in_a_d5_list_at_the_sha_is_red(gate: Setup, name: str) -> None:
    sha = commit_lists(gate.repo, **{name: "some/case  # a defect\n"})
    gate.move_to(sha)
    assert_red(gate.run(sha=sha), "d5_lists", name)


def test_every_row_names_where_its_value_was_read(gate: Setup) -> None:
    _, out, rows = gate.run()
    assert rows and all(row[2] for row in rows), out
    assert {row[2] for row in rows if row[0] == "ac5"} == {TABLE["ac5"]["evidence"]}
    assert {row[2] for row in rows if row[0].startswith("scip_oracle[")} == {
        f"oracle-{budget}/report.json" for budget in TABLE["scip_oracle"]["budgets"]
    }


def test_the_table_states_how_many_blocking_gates_are_green(gate: Setup) -> None:
    total = len(BLOCKING)
    _, out, _ = gate.run()
    assert f"{total}/{total} blocking gates green." in out
    (gate.evidence / TABLE["doors"]["evidence"]).unlink()
    code, out, _ = gate.run()
    assert code == 1 and f"{total - 1}/{total} blocking gates green; failing: doors." in out, out


def test_every_gate_has_its_decided_stage_and_is_printed_with_it(gate: Setup) -> None:
    stages = {name: spec["stage"] for name, spec in TABLE.items()}
    assert Counter(stages.values()) == {"blocks": 13, "after_publication": 2, "reported": 4, "2.0.1": 9}
    _, out, rows = gate.run()
    assert {row[0].split("[")[0]: row[6] for row in rows} == stages, out


@pytest.mark.parametrize("name", EVIDENCE_GATES)
def test_a_missing_gate_fails_the_exit_code_and_the_status_only_when_it_blocks(gate: Setup, name: str) -> None:
    (gate.evidence / TABLE[name]["evidence"]).unlink()
    code, out, rows = gate.run(extra=("--publish-status",))
    assert code == (1 if blocks(name) else 0), out
    assert status_call(gate)["state"] == ("failure" if blocks(name) else "success")
    assert unread(name) in verdicts(rows, name), out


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
    assert re.fullmatch(rf"(\d+)/\1 blocking gates green; evidence sha256 {digest}", fields["description"]), fields
    assert len(fields["description"]) <= 140


def test_a_red_run_sets_the_status_failure_and_leaks_no_value(gate: Setup) -> None:
    gate.write("hedge", {**GREEN_EVIDENCE["hedge"], "regressions": 1})
    code, out, _ = gate.run(extra=("--publish-status",))
    assert code == 1, out
    fields = status_call(gate)
    assert fields["state"] == "failure"
    assert re.fullmatch(r"\d+/\d+ blocking gates green; evidence sha256 [0-9a-f]{64}", fields["description"]), fields
    assert not re.match(r"(\d+)/\1 ", fields["description"])


def test_a_gate_not_measured_never_sets_success(gate: Setup) -> None:
    gate.drop("doors", "door_parity_mismatches")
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


# ---- the evidence file says what judged and what it read (R87 step 3), where it looks by default (step 4)


def inputs_of(text: str) -> list[str]:
    return [line for line in text.split("## Inputs\n", 1)[1].split("\n## ")[0].splitlines() if line.startswith("- ")]


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def test_the_evidence_file_names_the_judging_tree_and_the_policy_files(gate: Setup) -> None:
    code, out, _ = gate.run()
    text = (gate.evidence / f"EVIDENCE_{gate.sha}.md").read_text(encoding="utf-8")
    assert code == 0 and "## Judged by" in text and "## Judged by" in out, out
    state = "dirty" if git(ROOT, "status", "--porcelain", "--untracked-files=no") else "clean"
    assert f"- judging tree: {git(ROOT, 'rev-parse', 'HEAD')} ({state})" in text
    assert f"- release.toml sha256: {sha256_file(ROOT / 'eval' / 'oracle' / 'release.toml')}" in text
    assert f"- gates.toml sha256: {sha256_file(ROOT / 'eval' / 'oracle' / 'gates.toml')}" in text


def judge_copy(tmp_path: Path) -> Path:
    """The judge, its tables and what it imports, in a directory that is no git checkout."""
    copy = tmp_path / "copy"
    oracle = ROOT / "eval" / "oracle"
    scripts = ("scripts/release-gate.sh", "scripts/release_gate.py", "scripts/release/tree_version.py")
    for source in [*(ROOT / path for path in scripts), *oracle.glob("*.py"), oracle / "gates.toml", oracle / "release.toml"]:
        target = copy / source.relative_to(ROOT)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, target)
    return copy


def test_a_judge_outside_a_git_checkout_says_it_does_not_know_which_tree_it_is(gate: Setup, tmp_path: Path) -> None:
    copy = judge_copy(tmp_path)
    gate.script = copy / "scripts" / "release-gate.sh"
    code, out, _ = gate.run()
    assert code == 0, out
    assert "- judging tree: unknown (the judging tree is no git checkout)" in out


def test_a_required_name_that_gates_toml_does_not_hold_is_a_configuration_error(gate: Setup, tmp_path: Path) -> None:
    copy = judge_copy(tmp_path)
    table = (ROOT / "eval" / "oracle" / "release.toml").read_text(encoding="utf-8")
    unknown = "safety.no_such_line"
    edited = table.replace(
        'required = ["safety.incomplete_complete",', f'required = ["{unknown}", "safety.incomplete_complete",', 1
    )
    assert edited != table
    (copy / "eval" / "oracle" / "release.toml").write_text(edited, encoding="utf-8")
    gate.script = copy / "scripts" / "release-gate.sh"
    gate.write_oracle("default", [*verdict_lines("default"), {"gate": unknown, "status": "pass", "value": 0}])
    code, _, _ = gate.run()
    assert code == 2 and unknown in gate.stderr and "gates.toml does not hold" in gate.stderr, gate.stderr


def test_the_evidence_file_lists_every_input_with_its_digest_run_and_attempt(gate: Setup) -> None:
    gate.run()
    text = (gate.evidence / f"EVIDENCE_{gate.sha}.md").read_text(encoding="utf-8")
    listed = inputs_of(text)
    expected = []
    for name in EVIDENCE_GATES:
        files = [TABLE[name]["evidence"]]
        if name in PREFIX:
            files += [f"{PREFIX[name]}-{budget}/{leaf}" for budget in TABLE[name]["budgets"] for leaf in ("report.json", "sha")]
        run, attempt = (GREEN_EVIDENCE[name].get(k, "n/a") for k in ("run", "attempt"))
        expected += [f"- {file} sha256: {sha256_file(gate.evidence / file)}; run {run}; attempt {attempt}" for file in files]
    assert expected and sorted(listed) == sorted(expected), listed


def test_an_input_the_judge_could_not_read_is_listed_as_absent(gate: Setup) -> None:
    (gate.evidence / TABLE["ac5"]["evidence"]).unlink()
    gate.run()
    listed = inputs_of((gate.evidence / f"EVIDENCE_{gate.sha}.md").read_text(encoding="utf-8"))
    assert f"- {TABLE['ac5']['evidence']} sha256: absent; run n/a; attempt n/a" in listed


def test_the_new_sections_leave_the_table_rows_alone(gate: Setup) -> None:
    _, out, rows = gate.run()
    assert {row[5] for row in rows} == {"GREEN"} and len(rows) == len([ln for ln in out.splitlines() if ln.startswith("| ")]) - 2


def test_the_default_evidence_directory_is_the_evidence_repository_by_sha(gate: Setup, tmp_path: Path) -> None:
    home = tmp_path / "home"
    shutil.copytree(gate.evidence_repo, home / "diffctx-evidence")
    target = home / "diffctx-evidence" / "evidence" / gate.sha
    shutil.copytree(gate.evidence, target)
    command = [str(SCRIPT), "--sha", gate.sha, "--repo", str(gate.repo), "--binary", str(gate.binary)]
    env = {**os.environ, **gate.environment, "HOME": str(home)}
    done = subprocess.run(command, capture_output=True, text=True, check=False, env=env, cwd=tmp_path)
    assert done.returncode == 0, done.stdout
    assert (target / f"EVIDENCE_{gate.sha}.md").is_file()
    assert not (tmp_path / "gate-evidence").exists()


def test_a_run_with_no_evidence_directory_given_reads_the_evidence_repository_not_the_working_directory(gate: Setup) -> None:
    target = gate.evidence_repo / "evidence" / gate.sha
    shutil.copytree(gate.evidence, target)
    shutil.rmtree(gate.evidence)
    code, out, rows = gate.run(with_evidence=False)
    assert code == 0 and {row[5] for row in rows} == {"GREEN"}, out
    assert (target / f"EVIDENCE_{gate.sha}.md").is_file()


def test_a_soak_without_partial_limit_is_not_measured(gate: Setup) -> None:
    gate.drop("soak", "partial_limit")
    code, out, rows = gate.run()
    assert code == 1 and [r[5] for r in rows if r[0] == "soak" and r[1] == "partial_limit"] == ["NOT MEASURED"], out


# ---- known-bad inputs at every gate of the table (R87 step 7)


def resolved(limit: object) -> object:
    """A limit spelled `@section.name` is the number `gates.toml` holds under that name."""
    return oracle_limit(limit[1:])[1] if isinstance(limit, str) and limit.startswith("@") else limit


def number(value: object) -> bool:
    return isinstance(value, int | float) and not isinstance(value, bool)


FIELD_CASES = [
    (name, key, resolved(limit))
    for name in GREEN_EVIDENCE
    for key, limit in TABLE[name].items()
    if key not in RESERVED and not isinstance(limit, dict) and field_of(key) in GREEN_EVIDENCE[name]
]
STEPPED = [(n, k, limit) for n, k, limit in FIELD_CASES if k.endswith(SUFFIXES)]
NUMERIC = [(n, k, limit) for n, k, limit in STEPPED if number(limit)]


def field_verdicts(rows: list[tuple[str, ...]], name: str, field: str) -> list[str]:
    return [row[5] for row in rows if row[0] == name and row[1] == field]


@pytest.mark.parametrize(("name", "key", "limit"), FIELD_CASES, ids=lambda v: str(v))
def test_a_null_field_is_not_measured_at_every_gate(gate: Setup, name: str, key: str, limit: object) -> None:
    field = field_of(key)
    gate.write(name, {**GREEN_EVIDENCE[name], field: None})
    code, out, rows = gate.run()
    assert code == (1 if blocks(name) else 0) and field_verdicts(rows, name, field) == ["NOT MEASURED"], out


@pytest.mark.parametrize(("name", "key", "limit"), NUMERIC, ids=lambda v: str(v))
def test_a_negative_value_never_passes_at_any_gate(gate: Setup, name: str, key: str, limit: object) -> None:
    field = field_of(key)
    gate.write(name, {**GREEN_EVIDENCE[name], field: -1})
    code, out, rows = gate.run()
    assert code == (1 if blocks(name) else 0), out
    expected = "NOT MEASURED" if name == "p95" and field in P95_GUARDS else "RED"
    assert field_verdicts(rows, name, field) == [expected], out


@pytest.mark.parametrize(("name", "key", "limit"), STEPPED, ids=lambda v: str(v))
def test_a_value_one_step_past_its_threshold_is_red_at_every_gate(gate: Setup, name: str, key: str, limit: object) -> None:
    field = field_of(key)
    gate.write(name, {**GREEN_EVIDENCE[name], field: violating(key, limit)})
    code, out, rows = gate.run()
    assert code == (1 if blocks(name) else 0), out
    expected = unread(name) if emptied(key, limit) else "NOT MEASURED" if name == "p95" and field in P95_GUARDS else "RED"
    assert field_verdicts(rows, name, field) == [expected], out


P95_GUARDS = {"set", "cache_hit_share_second_run", "set_manifest_sha256"}
REQUIRED_LINES = [
    (name, line, budget) for name in PREFIX for budget in TABLE[name]["budgets"] for line in TABLE[name]["required"]
]


def past(line: str) -> float:
    suffix, limit = oracle_limit(line)
    return limit - 0.1 if suffix == "_min" else limit + 1


@pytest.mark.parametrize(("name", "line", "budget"), REQUIRED_LINES)
@pytest.mark.parametrize("kind", ["past the threshold", "negative"])
def test_a_required_line_labelled_pass_is_judged_by_its_value(gate: Setup, name: str, line: str, budget: str, kind: str) -> None:
    value = past(line) if kind == "past the threshold" else -1
    lines = [{**item, "status": "pass", "value": value} if item["gate"] == line else item for item in oracle_lines(name, budget)]
    gate.write_oracle(budget, lines, prefix=PREFIX[name])
    code, out, rows = gate.run()
    assert code == 1 and line_rows(rows, name, budget, line) == [(line, "RED")], out


@pytest.mark.parametrize(("name", "line", "budget"), REQUIRED_LINES)
@pytest.mark.parametrize("value", [None, True, "0.9", [0.9], float("nan")], ids=repr)
def test_a_required_line_labelled_pass_with_no_number_is_not_measured(
    gate: Setup, name: str, line: str, budget: str, value: object
) -> None:
    lines = [{**item, "status": "pass", "value": value} if item["gate"] == line else item for item in oracle_lines(name, budget)]
    gate.write_oracle(budget, lines, prefix=PREFIX[name])
    code, out, rows = gate.run()
    assert code == 1 and line_rows(rows, name, budget, line) == [(line, "NOT MEASURED")], out


@pytest.mark.parametrize(("name", "line", "budget"), REQUIRED_LINES)
def test_a_required_line_at_the_edge_of_its_threshold_is_green(gate: Setup, name: str, line: str, budget: str) -> None:
    gate.write_oracle(budget, oracle_lines(name, budget), prefix=PREFIX[name])
    code, out, rows = gate.run()
    assert code == 0 and line_rows(rows, name, budget, line) == [(line, "GREEN")], out


# ---- the synthetic kit: all 28 names pass, and removing any one input blocks admission naming it (step 8)

GATE_NAMES = 28


def test_the_generated_kit_passes_all_28_names_of_the_table(gate: Setup) -> None:
    code, out, rows = gate.run()
    names = {row[0].split("[")[0] for row in rows}
    assert code == 0 and names == {*TABLE, "binary"}, out
    assert f"GREEN: {len(BLOCKING)}/{len(BLOCKING)} blocking gates green." in out and len(names) == GATE_NAMES, out
    assert {row[5] for row in rows} == {"GREEN"}


def blocked_naming(gate: Setup, token: str, with_binary: bool = True) -> None:
    code, out, rows = gate.run(with_binary=with_binary)
    named = [row for row in rows if row[5] != "GREEN" and token in " ".join(row)]
    assert named, (token, out)
    stopped = any(blocks(row[0].split("[")[0]) for row in named)
    assert code == (1 if stopped else 0) and ("NOT GREEN" in out) == stopped, out
    assert (f"{len(BLOCKING)}/{len(BLOCKING)} blocking gates green." in out) != stopped, out


@pytest.mark.parametrize("name", EVIDENCE_GATES)
def test_removing_any_evidence_file_blocks_admission_and_names_it(gate: Setup, name: str) -> None:
    (gate.evidence / TABLE[name]["evidence"]).unlink()
    blocked_naming(gate, TABLE[name]["evidence"])


ORACLE_FILES = [(name, budget, leaf) for name in PREFIX for budget in TABLE[name]["budgets"] for leaf in ("report.json", "sha")]


@pytest.mark.parametrize(("name", "budget", "leaf"), ORACLE_FILES)
def test_removing_any_oracle_report_or_stamp_blocks_admission_and_names_it(
    gate: Setup, name: str, budget: str, leaf: str
) -> None:
    (gate.evidence / f"{PREFIX[name]}-{budget}" / leaf).unlink()
    blocked_naming(gate, f"{PREFIX[name]}-{budget}")


@pytest.mark.parametrize(("name", "line", "budget"), [*REQUIRED_LINES, *ZERO_BUDGETS])
def test_removing_any_verdict_line_blocks_admission_and_names_it(gate: Setup, name: str, line: str, budget: str) -> None:
    kept = [item for item in oracle_lines(name, budget) if item["gate"] != line]
    gate.write_oracle(budget, kept, prefix=PREFIX[name])
    blocked_naming(gate, line)


@pytest.mark.parametrize(("name", "key", "limit"), FIELD_CASES, ids=lambda v: str(v))
def test_removing_any_required_field_blocks_admission_and_names_it(gate: Setup, name: str, key: str, limit: object) -> None:
    field = field_of(key)
    gate.drop(name, field)
    blocked_naming(gate, TABLE[name]["evidence"] if only_reading(name, field) else field)


@pytest.mark.parametrize("name", ["known_red", "known_false_hedges"])
def test_removing_a_d5_list_at_the_sha_blocks_admission_and_names_it(gate: Setup, name: str) -> None:
    path = TABLE["d5_lists"]["rows_of"][name]
    git(gate.repo, "rm", "-q", path)
    git(gate.repo, "-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "no list")
    gate.move_to(git(gate.repo, "rev-parse", "HEAD"))
    blocked_naming(gate, path)


def test_removing_the_version_file_the_binary_or_the_protection_blocks_admission_and_names_it(gate: Setup) -> None:
    blocked_naming(gate, "provenance.engine.build", with_binary=False)
    gate.protection.unlink()
    blocked_naming(gate, "protection")
    gate.protection.write_text(json.dumps(PROTECTION), encoding="utf-8")
    version_file = TABLE["smoke"]["tree_version_file"]
    git(gate.repo, "rm", "-q", version_file)
    git(gate.repo, "-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "no version")
    gate.move_to(git(gate.repo, "rev-parse", "HEAD"))
    blocked_naming(gate, version_file)


def steps_of(job: str) -> list[dict]:
    return CD["jobs"][job]["steps"]


def test_the_stable_path_of_cd_requires_the_status_on_the_sha_it_builds_and_a_candidate_skips_it() -> None:
    (step,) = [s for s in steps_of("prepare-version") if "--require-status" in s.get("run", "")]
    assert "scripts/release-gate.sh" in step["run"] and "$RELEASE_SHA" in step["run"]
    assert step["env"]["RELEASE_SHA"] == "${{ github.sha }}"
    waived = " && inputs.version != '2.0.0'"
    assert step["if"] == "steps.kind.outputs.prerelease != 'true' && !inputs.build_only" + waived
    (same,) = [s for s in steps_of("prepare-version") if "stable_commit.py" in s.get("run", "")]
    assert same["if"] == "steps.kind.outputs.prerelease != 'true'" + waived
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
