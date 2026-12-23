"""Judge the release gates of one commit against `eval/oracle/release.toml` and write `EVIDENCE_<sha>.md`.

Every gate reads evidence that records the full sha it was measured on and is refused when that is not `--sha`; a gate
whose evidence is missing, is another commit's or is empty is red when it blocks and "not measured" when it does not; a
missing field is "not measured", and only a measured value inside its threshold is green. The exit status is 0 only when every gate of the stage `blocks` is green; the gates of the other
stages are read and printed and fail nothing.

Run it through `scripts/release-gate.sh`.
"""

from __future__ import annotations

import argparse
import dataclasses
import hashlib
import json
import math
import os
import re
import subprocess
import sys
import tempfile
import tomllib
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RELEASE_TABLE = ROOT / "eval" / "oracle" / "release.toml"
sys.path.insert(0, str(ROOT / "eval" / "oracle"))
from gates import COMPARE, SUFFIX_OPERATORS, Threshold, holds, limit_text, load_gates  # noqa: E402
from report import NOT_DECIDED, UNVERIFIED  # noqa: E402

sys.path.insert(0, str(ROOT / "scripts" / "release"))
from tree_version import cargo_spelling  # noqa: E402

GREEN, RED, UNMEASURED = "GREEN", "RED", "NOT MEASURED"
MISSING, FOREIGN, EMPTY = "missing", "another commit", "empty"
RESERVED = {
    "evidence",
    "rows_of",
    "budgets",
    "required",
    "zero",
    "zero_uncapped",
    "names_all",
    "data_among",
    "suites",
    "soft_hedges",
    "reviewed",
    "upper_bound_numerator",
    "tree_version_file",
    "uncounted_days",
    "look_at_deadline_stops",
    "manifest",
    "repo",
    "branch",
    "stage",
}
BLOCKS = "blocks"
STAGES = (BLOCKS, "after_publication", "reported", "2.0.1")
BOUND_TOLERANCE = 1e-9
VOCABULARY = "crates/diffctx-resolve/src/vocabulary.rs"
REPORT_DIRECTORIES = {"scip_oracle": "oracle", "holdout": "holdout"}
OPERATORS = {**{suffix: COMPARE[name] for suffix, name in SUFFIX_OPERATORS.items()}, "_is": lambda value, limit: value == limit}
OPERATOR_TEXT = {"_max": "<=", "_min": ">=", "_below": "<", "_is": "=="}
CEILINGS = ("_max", "_below")
PROTECTION_SEAM = "RELEASE_GATE_PROTECTION_FILE"
GH_SEAM = "RELEASE_GATE_GH"
STATUS_CONTEXT = "release-gate"
ORACLE_PASS = "pass"
GATES_TABLE = ROOT / "eval" / "oracle" / "gates.toml"


@dataclass(frozen=True)
class Row:
    gate: str
    check: str
    value: object
    limit: str
    verdict: str
    source: str = ""
    lacks: str = ""


class ConfigError(Exception):
    pass


def git_env() -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    return env | {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_SYSTEM": os.devnull}


def git(repo: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, check=False, env=git_env())


def gh_api(*args: str) -> subprocess.CompletedProcess[str]:
    """The one place the script talks to GitHub: `gh api <args>`, the executable replaceable through RELEASE_GATE_GH."""
    return subprocess.run([os.environ.get(GH_SEAM, "gh"), "api", *args], capture_output=True, text=True, check=False)


def comparable(value: object, limit: object) -> bool:
    if isinstance(value, bool) or isinstance(limit, bool):
        return isinstance(value, bool) and isinstance(limit, bool)
    if isinstance(limit, int | float):
        return isinstance(value, int | float)
    return isinstance(value, str) and isinstance(limit, str)


def judge_field(gate: str, key: str, limit: object, data: dict, gates: dict) -> Row:
    if limit == "read":
        field, suffix = key, ""
    else:
        suffix = next((s for s in OPERATORS if key.endswith(s)), None)
        if suffix is None:
            raise ConfigError(f"[{gate}] {key} is no threshold (_max, _min, _below, _is, or = 'read')")
        field = key.removesuffix(suffix)
    if isinstance(limit, str) and limit.startswith("@"):
        if limit[1:] not in gates:
            raise ConfigError(f"[{gate}] {key} names {limit}, which gates.toml does not hold")
        limit = gates[limit[1:]].limit
    value = data.get(field)
    shown = "read" if not suffix else f"{OPERATOR_TEXT[suffix]} {limit}"
    if value is None or (suffix and not comparable(value, limit)):
        return Row(gate, field, "n/a" if value is None else value, shown, UNMEASURED)
    if suffix == "_min" and value == 0 and isinstance(limit, int) and limit > 0:
        return Row(gate, field, value, shown, RED, lacks=EMPTY)
    ok = not suffix or OPERATORS[suffix](value, limit)
    if suffix in CEILINGS and number(value) and value < 0:
        return Row(gate, field, value, f"{shown}, never negative", RED)
    return Row(gate, field, value, shown, GREEN if ok else RED)


def judge_table(gate: str, table: dict, data: dict, gates: dict) -> list[Row]:
    return [
        judge_field(gate, key, limit, data, gates)
        for key, limit in table.items()
        if key not in RESERVED and not isinstance(limit, dict)
    ]


def number(value: object) -> bool:
    return isinstance(value, int | float) and not isinstance(value, bool)


def bound_rows(gate: str, sub: dict, item: dict) -> list[Row]:
    """A PRECISE cell's two derived claims: `upper_bound` is the numerator over `n`, and `data` names only blind sets."""
    n, bound, data = item.get("n"), item.get("upper_bound"), item.get("data")
    numerator, allowed = sub["upper_bound_numerator"], sub["data_among"]
    limit = f"== {numerator}/n"
    if not number(n) or not number(bound):
        rows = [Row(gate, "upper_bound", "n/a" if bound is None else bound, limit, UNMEASURED)]
    else:
        agrees = n > 0 and abs(bound - numerator / n) <= BOUND_TOLERANCE
        rows = [Row(gate, "upper_bound", bound, limit, GREEN if agrees else RED)]
    shown = f"only {', '.join(allowed)}"
    if not isinstance(data, list):
        return [*rows, Row(gate, "data", "n/a", shown, UNMEASURED)]
    outside = sorted({str(name) for name in data} - set(allowed))
    value = ", ".join(outside) if outside else ", ".join(map(str, data)) or "no data named"
    return [*rows, Row(gate, "data", value, shown, GREEN if data and not outside else RED)]


def each_rows(gate: str, table: dict, data: dict, gates: dict) -> list[Row]:
    """A sub-table `[gate.<field>]` holds the thresholds of every element of the evidence's list `<field>`."""
    rows: list[Row] = []
    for field, sub in ((key, value) for key, value in table.items() if isinstance(value, dict)):
        items = data.get(field)
        if not isinstance(items, list):
            rows.append(Row(gate, field, "n/a", "a list of objects", UNMEASURED))
            continue
        if not items and "names_all" in sub:
            rows.append(Row(gate, field, "n/a", "a list of objects", RED, lacks=EMPTY))
            continue
        named = {item.get("name") for item in items if isinstance(item, dict)}
        rows += [
            Row(gate, name, "absent", f"a `{field}` element named {name}", UNMEASURED)
            for name in sub.get("names_all", [])
            if name not in named
        ]
        for index, item in enumerate(items):
            if not isinstance(item, dict):
                rows.append(Row(gate, f"{field}[{index}]", item, "an object", RED))
                continue
            label = (
                item["name"] if isinstance(item.get("name"), str) else "/".join(v for v in item.values() if isinstance(v, str))
            )
            judged = judge_table(gate, sub, item, gates)
            if "upper_bound_numerator" in sub:
                judged += bound_rows(gate, sub, item)
            rows += [dataclasses.replace(row, check=f"{label or f'{field}[{index}]'} {row.check}") for row in judged]
    return rows


def read_evidence(gate: str, table: dict, evidence: Path, sha: str) -> tuple[dict | None, Row | None]:
    """The gate's evidence, or the one row that refuses it: missing, unreadable, unstamped or from another commit."""
    path = evidence / table["evidence"]
    if not path.is_file():
        return None, Row(gate, "evidence", "n/a", f"{path.name} recorded on {sha[:12]}", RED, lacks=MISSING)
    nothing = Row(gate, "evidence", "n/a", f"{path.name} with a reading of {sha[:12]}", RED, lacks=EMPTY)
    if not path.read_bytes().strip():
        return None, nothing
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except ValueError as error:
        return None, Row(gate, "evidence", f"{path.name} unreadable: {error}", "valid JSON", RED)
    if not data or (isinstance(data, dict) and data.get("sha") == sha and not data.keys() - {"sha", "reads"}):
        return None, nothing
    return stamped(gate, path.name, data, data.get("sha") if isinstance(data, dict) else None, sha)


def stamped(gate: str, name: str, data: dict | None, recorded: object, sha: str) -> tuple[dict | None, Row | None]:
    if recorded is None:
        return None, Row(gate, "sha", "n/a", f"{name} records {sha[:12]}", UNMEASURED)
    if recorded != sha:
        return None, Row(gate, "sha", str(recorded)[:12], f"== {sha[:12]} in {name}", RED, lacks=FOREIGN)
    return data, None


def gate_rows(
    gate: str, table: dict, evidence: Path, sha: str, gates: dict, finish: Callable[[dict, list[Row]], list[Row]] | None = None
) -> list[Row]:
    """The flat fields of the evidence, a list field counting as its length, then the thresholds of each list element."""
    data, refused = read_evidence(gate, table, evidence, sha)
    return [refused] if refused else judged_rows(gate, table, data or {}, gates, finish)


def judged_rows(
    gate: str, table: dict, data: dict, gates: dict, finish: Callable[[dict, list[Row]], list[Row]] | None = None
) -> list[Row]:
    counts = {key: len(value) if isinstance(value, list) else value for key, value in data.items()}
    rows = judge_table(gate, table, counts, gates) + each_rows(gate, table, data, gates)
    return finish(data, rows) if finish else rows


def declared_precise(repo: Path, sha: str) -> tuple[set[tuple[str, str]] | None, str]:
    """The `PRECISE` cells of `vocabulary.rs` at `sha`, each relation under the name `RelationKind::name` prints.

    `None` with the reason when the file or the const cannot be read: an unreadable set is never an empty one.
    """
    shown = git(repo, "show", f"{sha}:{VOCABULARY}")
    if shown.returncode:
        return None, f"{VOCABULARY} unreadable at {sha[:12]}"
    text = re.sub(r"/\*.*?\*/|//[^\n]*", "", shown.stdout, flags=re.DOTALL)
    const = re.search(r"\bconst PRECISE:\s*&\[\(&str,\s*RelationKind\)\]\s*=\s*&\[(.*?)\];", text, flags=re.DOTALL)
    start = re.search(r"\bfn name\(self\)[^{]*\{", text)
    if const is None or start is None:
        return None, "no `const PRECISE` or no `RelationKind::name` in the file"
    depth, end = 1, start.end()
    while depth and end < len(text):
        depth += {"{": 1, "}": -1}.get(text[end], 0)
        end += 1
    printed = dict(re.findall(r'Self::(\w+)\s*=>\s*"([^"]*)"', text[start.end() : end]))
    pair = r'\(\s*"([^"]*)"\s*,\s*(?:RelationKind|Self)::(\w+)\s*\)'
    pairs = re.findall(pair, const.group(1))
    if re.sub(r"[\s,]", "", re.sub(pair, "", const.group(1))) or any(kind not in printed for _, kind in pairs):
        return None, "the `PRECISE` list is not a list of (language, RelationKind::X) pairs"
    return {(language, printed[kind]) for language, kind in pairs}, ""


def precise_rows(table: dict, repo: Path, evidence: Path, sha: str, gates: dict) -> list[Row]:
    """Only the cells `PRECISE` declares at `sha` are judged, each must be reported, and the tier table is read at `sha`."""
    gate = "precise"
    data, refused = read_evidence(gate, table, evidence, sha)
    if refused:
        return [refused]
    data = data or {}
    declared, why = declared_precise(repo, sha)
    extra: list[Row] = []
    if declared is None:
        extra.append(Row(gate, "PRECISE", why, "a list read from vocabulary.rs", UNMEASURED))
    elif isinstance(data.get("cells"), list):
        cells = data["cells"]
        reported = {(c.get("language"), c.get("relation")) for c in cells if isinstance(c, dict)}
        extra += [
            Row(gate, f"{language}/{relation}", "absent", "a `cells` element for each declared cell", RED)
            for language, relation in sorted(declared - reported)
        ]
        data = {
            **data,
            "cells": [c for c in cells if not isinstance(c, dict) or (c.get("language"), c.get("relation")) in declared],
        }
    recorded = data.get("tier_table_sha")
    if recorded is None:
        tier = Row(gate, "tier_table_sha", "n/a", f"== {sha[:12]}", UNMEASURED)
    else:
        verdict, lacks = (GREEN, "") if recorded == sha else (RED, FOREIGN)
        tier = Row(gate, "tier_table_sha", str(recorded)[:12], f"== {sha[:12]}", verdict, lacks=lacks)
    return judged_rows(gate, table, data, gates, lambda _, rows: [*rows, *extra, tier])


def tree_version_finish(gate: str, table: dict, repo: Path, sha: str) -> Callable[[dict, list[Row]], list[Row]]:
    """The evidence's `version` is the one the tree carries at `sha`, in the module's spelling or Cargo's."""

    def finish(data: dict, rows: list[Row]) -> list[Row]:
        recorded, path = data.get("version"), table["tree_version_file"]
        shown = "n/a" if recorded is None else str(recorded)
        shown_limit = f"== __version__ of {path} at {sha[:12]}"
        text = git(repo, "show", f"{sha}:{path}")
        tree = re.search(r"""__version__\s*=\s*["']([^"']+)["']""", text.stdout) if text.returncode == 0 else None
        if recorded is None or tree is None:
            return [*rows, Row(gate, "version", shown, shown_limit, UNMEASURED)]
        version = tree.group(1)
        try:
            spellings = {version, cargo_spelling(version)}
        except ValueError:
            spellings = {version}
        return [*rows, Row(gate, "version", shown, f"== {version}", GREEN if recorded in spellings else RED)]

    return finish


def p95_finish(table: dict, evidence_repo: Path) -> Callable[[dict, list[Row]], list[Row]]:
    """A warm p95 is read only on the owner's set, its manifest unchanged and a second run that hit the cache."""

    def finish(data: dict, rows: list[Row]) -> list[Row]:
        manifest = evidence_repo / table["manifest"]
        recorded = data.get("set_manifest_sha256")
        digest = hashlib.sha256(manifest.read_bytes()).hexdigest() if manifest.is_file() else None
        limit = f"== sha256 of {table['manifest']} in the evidence repository"
        if recorded is None or digest is None:
            hashed = Row("p95", "set_manifest_sha256", "n/a" if recorded is None else str(recorded)[:12], limit, UNMEASURED)
        else:
            hashed = Row("p95", "set_manifest_sha256", str(recorded)[:12], limit, GREEN if recorded == digest else RED)
        rows = [row for row in rows if row.check != "set_manifest_sha256"] + [hashed]
        preconditions = [row for row in rows if row.check in {"set", "cache_hit_share_second_run", "set_manifest_sha256"}]
        if len(preconditions) == 3 and all(row.verdict == GREEN for row in preconditions):
            return rows
        return [dataclasses.replace(row, verdict=UNMEASURED) for row in rows]

    return finish


def d5_rows(table: dict, repo: Path, sha: str, gates: dict) -> list[Row]:
    counts: dict[str, int] = {}
    unread: list[Row] = []
    for name, path in table["rows_of"].items():
        shown = git(repo, "show", f"{sha}:{path}")
        if shown.returncode:
            unread.append(Row("d5_lists", name, "n/a", f"{path} at {sha[:12]}", RED, lacks=MISSING))
        else:
            counts[name] = sum(1 for line in shown.stdout.splitlines() if line.strip() and line[0] != "#")
    return unread + judge_table("d5_lists", table, counts, gates)


def oracle_rows(gate: str, table: dict, evidence: Path, sha: str, others: bool, gates: dict[str, Threshold]) -> list[Row]:
    directory = REPORT_DIRECTORIES[gate]
    return [
        row
        for budget in table["budgets"]
        for row in labelled(
            oracle_budget_rows(gate, table, evidence, sha, budget, others, gates), f"{directory}-{budget}/report.json"
        )
    ]


def oracle_budget_rows(
    gate: str, table: dict, evidence: Path, sha: str, budget: str, others: bool, gates: dict[str, Threshold]
) -> list[Row]:
    """One budget's `<directory>-<budget>/report.json`: the required verdict lines, the `zero` ones read as counts of 0.

    `zero_<budget>` adds the lines asked of that budget only.
    """
    name = f"{gate}[{budget}]"
    directory = f"{REPORT_DIRECTORIES[gate]}-{budget}"
    stamp, report = evidence / directory / "sha", evidence / directory / "report.json"
    if not stamp.is_file() or not report.is_file():
        return [Row(name, "evidence", "n/a", f"{directory}/sha and report.json at {sha[:12]}", RED, lacks=MISSING)]
    _, refused = stamped(name, directory, None, stamp.read_text("utf-8").strip(), sha)
    if refused:
        return [refused]
    try:
        lines = [line for line in json.loads(report.read_text("utf-8"))["verdict"] if isinstance(line, dict)]
    except (ValueError, KeyError, TypeError) as error:
        return [Row(name, "report.json", f"unreadable: {error!r}", "a verdict list", RED)]
    if not lines:
        return [Row(name, "report.json", "n/a", "a verdict list with a line", RED, lacks=EMPTY)]
    zero = [*table.get("zero", []), *table.get(f"zero_{budget}", [])]
    rows = [
        oracle_row(
            name,
            line_name,
            [
                counted(line) if line_name in zero else rechecked(gate, line, gates)
                for line in lines
                if line.get("gate") == line_name
            ],
        )
        for line_name in [*table["required"], *zero]
    ]
    named = {*table["required"], *zero}
    failing = sorted({str(line.get("gate")) for line in lines if line.get("status") == "fail" and line.get("gate") not in named})
    if not others:
        return rows
    return [*rows, Row(name, "other gates", ", ".join(failing) or "none fail", "no line fails", RED if failing else GREEN)]


def counted(line: dict) -> dict:
    """Where the table says `zero`, the line's value alone decides: a real number, 0 passes, any other fails, none is unmeasured.

    A 0 the report itself does not stand behind (missing data, no fresh mark) is no pass.
    """
    value = line.get("value")
    if not number(value) or math.isnan(value):
        return {**line, "status": "not measured", "limit": "== 0"}
    if value == 0 and line.get("status") in (NOT_DECIDED, UNVERIFIED):
        return {**line, "limit": "== 0"}
    return {**line, "status": ORACLE_PASS if value == 0 else "fail", "limit": "== 0"}


def rechecked(gate: str, line: dict, gates: dict[str, Threshold]) -> dict:
    """A required line passes by its value against `gates.toml`, not by its label: a number inside the threshold, never negative."""
    if line.get("status") != ORACLE_PASS:
        return line
    if line.get("gate") not in gates:
        raise ConfigError(f"[{gate}] requires {line.get('gate')}, which gates.toml does not hold")
    threshold, value = gates[line["gate"]], line.get("value")
    if not number(value) or math.isnan(value):
        return {**line, "status": "not measured"}
    negative = threshold.op in ("max", "below") and value < 0
    return line if holds(threshold, value) and not negative else {**line, "status": "fail", "limit": limit_text(threshold)}


def oracle_row(gate: str, name: str, lines: list[dict]) -> Row:
    if not lines:
        return Row(gate, name, "n/a", "every line passes", UNMEASURED)
    failing = [line for line in lines if line.get("status") == "fail"]
    passing = sum(line.get("status") == ORACLE_PASS for line in lines)
    if failing:
        first = failing[0]
        return Row(
            gate, name, f"{first.get('source')}: {first.get('value')} ({len(failing)} failing)", first.get("limit", ""), RED
        )
    verdict = GREEN if passing == len(lines) else UNMEASURED
    return Row(gate, name, f"{passing}/{len(lines)} lines pass", lines[0].get("limit", ""), verdict)


def binary_rows(binary: Path | None, sha: str) -> list[Row]:
    gate, limit = "binary", f"== {sha[:12]}"
    if binary is None:
        return [Row(gate, "provenance.engine.build", "n/a", limit, RED, lacks=MISSING)]
    with tempfile.TemporaryDirectory() as scratch:
        repo = Path(scratch)
        for step in (("init", "-q", "-b", "main"), ("config", "user.name", "gate"), ("config", "user.email", "gate@localhost")):
            git(repo, *step)
        for number in (1, 2):
            (repo / "a.py").write_text(f"def a():\n    return {number}\n", encoding="utf-8")
            git(repo, "add", "a.py")
            git(repo, "commit", "-q", "-m", f"c{number}")
        answer = subprocess.run(
            [str(binary), ".", "--diff", "HEAD~1..HEAD", "-f", "json", "--no-content"],
            cwd=repo,
            capture_output=True,
            text=True,
            check=False,
            timeout=300,
            env=git_env(),
        )
    if answer.returncode:
        return [Row(gate, "provenance.engine.build", f"binary exited {answer.returncode}", limit, RED)]
    try:
        built = json.loads(answer.stdout)["provenance"]["engine"].get("build")
    except (ValueError, KeyError, TypeError):
        return [Row(gate, "provenance.engine.build", "no provenance in the answer", limit, RED)]
    if built is None:
        return [Row(gate, "provenance.engine.build", "unstamped (a +source build names no commit)", limit, RED)]
    verdict, lacks = (GREEN, "") if built == sha else (RED, FOREIGN)
    return [Row(gate, "provenance.engine.build", str(built)[:12], limit, verdict, lacks=lacks)]


def protection_text(table: dict) -> tuple[str | None, str]:
    seam = os.environ.get(PROTECTION_SEAM)
    if seam:
        try:
            return Path(seam).read_text(encoding="utf-8"), f"read from {seam}"
        except OSError as error:
            return None, f"{seam} unreadable: {error.strerror}"
    endpoint = f"repos/{table['repo']}/branches/{table['branch']}/protection"
    done = gh_api(endpoint)
    return (
        (done.stdout, endpoint)
        if done.returncode == 0
        else (None, done.stderr.strip().splitlines()[0] if done.stderr else "gh failed")
    )


def protection_rows(table: dict, gates: dict) -> tuple[list[Row], list[str]]:
    gate = "branch_protection"
    text, source = protection_text(table)
    if text is None:
        return [Row(gate, "protection", source, "readable with gh", RED, lacks=MISSING)], []
    try:
        data = json.loads(text)
        if not data:
            return [Row(gate, "protection", "n/a", "readable with gh", RED, lacks=EMPTY)], []
        enforced = data["enforce_admins"]["enabled"]
    except (ValueError, KeyError, TypeError):
        return [Row(gate, "enforce_admins", "no enforce_admins.enabled in the answer", "readable", UNMEASURED)], []
    checks = data.get("required_status_checks") or {}
    required = sorted({*checks.get("contexts", []), *(c["context"] for c in checks.get("checks", []))})
    return judge_table(gate, table, {"enforce_admins": enforced}, gates), required


def labelled(rows: list[Row], source: str) -> list[Row]:
    return [dataclasses.replace(row, source=row.source or source) for row in rows]


def staged(row: Row, table: dict) -> Row:
    """A blocking gate with nothing to judge is red, any other is not measured; either way the row says what it lacks."""
    if not row.lacks:
        return row
    verdict = RED if table[row.gate.split("[")[0]]["stage"] == BLOCKS else UNMEASURED
    value = row.lacks if row.value == "n/a" else f"{row.value} ({row.lacks})"
    return dataclasses.replace(row, value=value, verdict=verdict)


def collect(
    table: dict, repo: Path, evidence: Path, sha: str, binary: Path | None, evidence_repo: Path
) -> tuple[list[Row], list[str]]:
    gates = load_gates()
    rows: list[Row] = []
    for gate, spec in table.items():
        if spec.get("stage") not in STAGES:
            raise ConfigError(f"[{gate}] stage is not one of {', '.join(STAGES)}")
        if gate == "d5_lists":
            rows += labelled(d5_rows(spec, repo, sha, gates), "files at the sha")
        elif gate in REPORT_DIRECTORIES:
            rows += labelled(gate_rows(gate, spec, evidence, sha, gates), spec["evidence"])
            rows += oracle_rows(gate, spec, evidence, sha, gate == "scip_oracle", gates)
        elif gate == "precise":
            rows += labelled(precise_rows(spec, repo, evidence, sha, gates), spec["evidence"])
        elif "tree_version_file" in spec:
            finish = tree_version_finish(gate, spec, repo, sha)
            rows += labelled(gate_rows(gate, spec, evidence, sha, gates, finish), spec["evidence"])
        elif gate == "p95":
            rows += labelled(gate_rows(gate, spec, evidence, sha, gates, p95_finish(spec, evidence_repo)), spec["evidence"])
        elif gate in ("binary", "branch_protection"):
            continue
        else:
            rows += labelled(gate_rows(gate, spec, evidence, sha, gates), spec["evidence"])
    rows += labelled(binary_rows(binary, sha), "--binary")
    protection, required = protection_rows(table["branch_protection"], gates)
    rows += labelled(protection, "gh api branch protection")
    return [staged(row, table) for row in rows], required


def cell(value: object) -> str:
    return str(value).replace("|", "\\|").replace("\n", " ")


@dataclass(frozen=True)
class Verdict:
    blocking: int
    failed: list[str]

    @property
    def green(self) -> bool:
        return self.blocking > 0 and not self.failed

    @property
    def count(self) -> str:
        return f"{self.blocking - len(self.failed)}/{self.blocking} blocking gates green"


def release_verdict(table: dict, rows: list[Row]) -> Verdict:
    """Only a blocking gate fails a release: a row of it (a `[budget]` one too) not green, or no row at all."""
    judged = [(row.gate.split("[")[0], row.verdict) for row in rows]
    blocking = [name for name, spec in table.items() if spec["stage"] == BLOCKS]
    failed = [name for name in blocking if {verdict for gate, verdict in judged if gate == name} != {GREEN}]
    return Verdict(len(blocking), failed)


def sha256_of(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def judged_by(table_path: Path, gates_path: Path) -> list[str]:
    """What judged: the policy files' digests, and the commit of the judging tree and whether it differed from it."""
    head = git(ROOT, "rev-parse", "HEAD")
    state = git(ROOT, "status", "--porcelain", "--untracked-files=no")
    if head.returncode or state.returncode:
        tree = "unknown (the judging tree is no git checkout)"
    else:
        tree = f"{head.stdout.strip()} ({'dirty' if state.stdout.strip() else 'clean'})"
    return [
        f"judging tree: {tree}",
        f"{table_path.name} sha256: {sha256_of(table_path)}",
        f"{gates_path.name} sha256: {sha256_of(gates_path)}",
    ]


def origin(spec: dict, evidence: Path) -> tuple[object, object]:
    """The `run` and `attempt` the gate's evidence file says it came from, `n/a` when it names none."""
    try:
        data = json.loads((evidence / spec["evidence"]).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        data = None
    found = data if isinstance(data, dict) else {}
    return found.get("run", "n/a"), found.get("attempt", "n/a")


def input_lines(table: dict, evidence: Path) -> list[str]:
    """Every file the judge read from the evidence directory, with its sha256 and the run and attempt it came from."""
    lines: list[str] = []
    for gate, spec in table.items():
        if "evidence" not in spec:
            continue
        run, attempt = origin(spec, evidence)
        names = [spec["evidence"]]
        if gate in REPORT_DIRECTORIES:
            directories = (f"{REPORT_DIRECTORIES[gate]}-{budget}" for budget in spec["budgets"])
            names += [f"{directory}/{name}" for directory in directories for name in ("report.json", "sha")]
        for name in names:
            digest = sha256_of(evidence / name) if (evidence / name).is_file() else "absent"
            lines.append(f"{name} sha256: {digest}; run {run}; attempt {attempt}")
    return lines


def render(sha: str, table: dict, rows: list[Row], required: list[str], judges: list[str], inputs: list[str]) -> str:
    verdict = release_verdict(table, rows)
    verdicts = [row.verdict for row in rows]
    counts = f"In all stages: {verdicts.count(RED)} red rows, {verdicts.count(UNMEASURED)} not measured."
    summary = (
        f"GREEN: {verdict.count}. {counts}"
        if verdict.green
        else f"NOT GREEN: {verdict.count}; failing: {', '.join(verdict.failed)}. {counts} A gate not measured is not a pass."
    )
    lines = [
        f"# Release gates for {sha}",
        "",
        summary,
        "",
        "| Gate | Check | Source | Value | Limit | Verdict | Stage |",
        "| --- | --- | --- | --- | --- | --- | --- |",
    ]
    lines += [
        f"| {cell(r.gate)} | {cell(r.check)} | {cell(r.source)} | {cell(r.value)} | {cell(r.limit)} | {r.verdict} "
        f"| {table[r.gate.split('[')[0]]['stage']} |"
        for r in rows
    ]
    lines += ["", f"Required checks on the protected branch: {', '.join(required) if required else 'none listed'}.", ""]
    sections = [("Judged by", judges), ("Inputs", inputs)]
    for title, items in sections:
        lines += [f"## {title}", "", *(f"- {item}" for item in items), ""]
    return "\n".join(lines)


def status_description(verdict: Verdict, evidence_file: Path) -> str:
    """What the commit status says: how many gates are green and the evidence file's digest; no value, name or path."""
    digest = hashlib.sha256(evidence_file.read_bytes()).hexdigest()
    return f"{verdict.count}; evidence sha256 {digest}"


def publish_status(table: dict, sha: str, rows: list[Row], evidence_file: Path) -> bool:
    """Set `release-gate` on the commit to this run's verdict (a stale success is replaced)."""
    verdict = release_verdict(table, rows)
    done = gh_api(
        f"repos/{table['branch_protection']['repo']}/statuses/{sha}",
        "-f",
        f"state={'success' if verdict.green else 'failure'}",
        "-f",
        f"context={STATUS_CONTEXT}",
        "-f",
        f"description={status_description(verdict, evidence_file)}",
    )
    if done.returncode:
        print(f"release-gate: the status was not set: {done.stderr.strip()}", file=sys.stderr)
    return done.returncode == 0


def require_status(table: dict, sha: str) -> int:
    """0 only when the commit carries `release-gate` = success; 1 when it does not, 2 when GitHub cannot be asked."""
    done = gh_api(f"repos/{table['branch_protection']['repo']}/commits/{sha}/status")
    if done.returncode:
        print(f"release-gate: cannot read the commit status of {sha}: {done.stderr.strip()}", file=sys.stderr)
        return 2
    try:
        found = [s for s in json.loads(done.stdout)["statuses"] if s["context"] == STATUS_CONTEXT]
    except (ValueError, KeyError, TypeError):
        print("release-gate: the commit status answer is not a status list", file=sys.stderr)
        return 2
    if not found or found[0]["state"] != "success":
        state = found[0]["state"] if found else "absent"
        print(f"release-gate: {STATUS_CONTEXT} is {state} on {sha}: a stable release needs it success", file=sys.stderr)
        return 1
    print(f"release-gate: {STATUS_CONTEXT} success on {sha}: {found[0].get('description', '')}")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="release-gate.sh", description=__doc__)
    parser.add_argument("--sha", required=True, help="the commit every gate is measured on")
    parser.add_argument("--evidence", type=Path, help="the evidence directory (default: <evidence repository>/evidence/<sha>)")
    parser.add_argument("--binary", type=Path, help="the diffctx binary under test; its provenance.engine.build must be --sha")
    parser.add_argument("--repo", type=Path, default=ROOT, help="the repository the sha belongs to")
    parser.add_argument(
        "--evidence-repo",
        type=Path,
        default=Path.home() / "diffctx-evidence",
        help="the evidence repository whose `sets/` hold the measurement set manifests",
    )
    parser.add_argument("--out", type=Path, help="where EVIDENCE_<sha>.md goes (default: the evidence directory)")
    parser.add_argument(
        "--publish-status", action="store_true", help="set the commit status `release-gate` from this run's verdict"
    )
    parser.add_argument(
        "--require-status", action="store_true", help="judge nothing: exit 0 only when --sha carries `release-gate` success"
    )
    options = parser.parse_args(argv)
    resolved = git(options.repo, "rev-parse", "--verify", "--quiet", f"{options.sha}^{{commit}}")
    if resolved.returncode:
        print(f"release-gate: {options.sha} is no commit of {options.repo}", file=sys.stderr)
        return 2
    sha = resolved.stdout.strip()
    if options.require_status:
        return require_status(tomllib.loads(RELEASE_TABLE.read_text(encoding="utf-8")), sha)
    evidence = options.evidence or options.evidence_repo / "evidence" / sha
    try:
        table = tomllib.loads(RELEASE_TABLE.read_text(encoding="utf-8"))
        rows, required = collect(table, options.repo, evidence, sha, options.binary, options.evidence_repo)
    except ConfigError as error:
        print(f"release-gate: {RELEASE_TABLE}: {error}", file=sys.stderr)
        return 2
    report = render(sha, table, rows, required, judged_by(RELEASE_TABLE, GATES_TABLE), input_lines(table, evidence))
    out = options.out or evidence
    out.mkdir(parents=True, exist_ok=True)
    evidence_file = out / f"EVIDENCE_{sha}.md"
    evidence_file.write_text(report, encoding="utf-8")
    print(report)
    if options.publish_status and not publish_status(table, sha, rows, evidence_file):
        return 2
    return 0 if release_verdict(table, rows).green else 1


if __name__ == "__main__":
    raise SystemExit(main())
