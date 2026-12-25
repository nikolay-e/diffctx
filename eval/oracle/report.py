"""Merge the oracle's measurement, the harness report, and the metamorphic and fault outcomes into one table.

Rows are Tier x language x relation: precision, recall, abstention share, false-complete-negatives, weak
candidates per answer, and index completeness. Markdown for reading, JSON for comparing rounds.

Inputs besides the oracle run directory are read tolerantly (a JSON list, an object with a list, JSON lines
or a `cargo test` log):
  harness      DIFFCTX_ORACLE_REPORT of the YAML corpus (`diffctx.oracle-report.v1`, tests/cases/impact/SCHEMA.md):
               per case `mode`, `language`, `state`, `targets` rows {target, relation, tp, fp, fn}, `empty`,
               `disclosed`, `absence_claims`, `kind_mismatches`
  metamorphic  the `cargo test --test metamorphic` log, or records with `name`, `state`
  faults       the `cargo test --test git_faults` log, or records with `name`, `state`, `false_complete_negative`
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from collections import Counter, defaultdict
from dataclasses import dataclass
from pathlib import Path

import adjudication
import cellstate
import paired
from compare import COUNT_ONLY_COVER, COUNTING_BASIS
from corpus import ROOT
from gates import Threshold, holds, limit_text, load_gates
from model import UNCAPPED_BUDGET
from tables import budget_label, table

TIERS = {
    "python": 1,
    "typescript": 1,
    "rust": 1,
    "kotlin": 1,
    "go": 2,
    "java": 2,
    "swift": 2,
    "sql": 2,
    "shell": 2,
    "config": 2,
    "web": 2,
    "other": 3,
}


LIBTEST_LINE = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|ignored)")
LIBTEST_STATES = {"ok": "pass", "FAILED": "fail", "ignored": "ignored"}


def parse_libtest(text: str) -> list[dict]:
    """Outcomes from the default `cargo test` output; a property that guards a known-red case passes there."""
    found = (LIBTEST_LINE.match(line) for line in text.splitlines())
    return [{"name": m.group(1), "state": LIBTEST_STATES[m.group(2)]} for m in found if m]


def read_records(path: Path) -> list[dict]:
    """A JSON list, an object holding a list, JSON lines, or a `cargo test` log."""
    text = path.read_text(encoding="utf-8").strip()
    if not text:
        return []
    outcomes = parse_libtest(text)
    if outcomes:
        return outcomes
    try:
        data = json.loads(text)
    except json.JSONDecodeError:
        return [json.loads(line) for line in text.splitlines() if line.strip()]
    if isinstance(data, dict):
        data = next((v for v in data.values() if isinstance(v, list)), [data])
    return [r for r in data if isinstance(r, dict)]


def read_json_lines(path: Path) -> list[dict]:
    """Strictly one JSON object per line: a file of one row holding a list is not the object-with-a-list `read_records` takes."""
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def _ratio(numerator: float, denominator: float) -> float | None:
    return None if denominator == 0 else round(numerator / denominator, 3)


def scip_rows(cells: list[dict]) -> list[dict]:
    groups: dict[tuple, dict] = defaultdict(lambda: Counter())
    answers: dict[tuple, set] = defaultdict(set)
    for cell in cells:
        key = (cell["language"], cell["mode"], cell["kind"])
        total = groups[key]
        for field in ("truth", "tp", "tp_weak", "fn", "fp", "fp_weak", "kind_mismatches"):
            total[field] += cell[field]
        total["truth_affected"] += cell.get("truth_affected", cell["truth"])
        total["tp_affected"] += cell.get("tp_affected", cell["tp"])
        total["folded"] += cell.get("folded", 0)
        total["false_fold"] += cell.get("false_fold", 0)
        total["incomplete_complete"] += cell.get("incomplete_complete", 0)
        total["counted_incomplete"] += "incomplete_complete" in cell
        total["cells"] += 1
        total["abstained"] += bool(cell["abstained"])
        total["fcn"] += bool(cell["fcn"])
        answers[key].add((cell["repo"], cell["commit"], cell["mode"]))
    rows = []
    for (language, mode, kind), t in sorted(groups.items()):
        rows.append(
            {
                "tier": TIERS.get(language, 3),
                "language": language,
                "mode": mode,
                "relation": kind,
                "cells": t["cells"],
                "truth": t["truth"],
                "precision": _ratio(t["tp"], t["tp"] + t["fp"]),
                "recall": _ratio(t["tp"], t["truth"]),
                "truth_affected": t["truth_affected"],
                "recall_affected": _ratio(t["tp_affected"], t["truth_affected"]),
                "recall_with_candidates": _ratio(t["tp"] + t["tp_weak"], t["truth"]),
                "abstention_share": _ratio(t["abstained"], t["cells"]),
                "false_complete_negatives": t["fcn"],
                "incomplete_complete": (
                    t["incomplete_complete"] if t["counted_incomplete"] else None
                ),  # cells of older runs lack it
                "folded": t["folded"],
                "false_fold": t["false_fold"],
                "weak_per_answer": _ratio(t["tp_weak"] + t["fp_weak"], len(answers[(language, mode, kind)])),
                "kind_mismatches": t["kind_mismatches"],
            }
        )
    return rows


@dataclass(frozen=True)
class LoadedRun:
    path: Path
    engine: str | None
    budget: int | None
    fresh: bool = (
        False  # the mark of a `measure` run whose answers the engine gave in that run: only such a run decides a safety row
    )

    @property
    def cells(self) -> list[dict]:
        found = self.path / "cells.jsonl"
        return read_records(found) if found.exists() else []


def load_run(spec: str) -> LoadedRun:
    """`DIR` or `DIR@BUDGET`: the directory of one measure run; its `run.json` says which engine and budget made it.

    `@BUDGET` (a token count or `uncapped`) names the budget of a run measured before `run.json` existed.
    """
    directory, _, given = spec.partition("@")
    path = Path(directory)
    meta_file = path / "run.json"
    meta = json.loads(meta_file.read_text(encoding="utf-8")) if meta_file.exists() else {}
    budget = (UNCAPPED_BUDGET if given == "uncapped" else int(given)) if given else meta.get("budget")
    return LoadedRun(path, meta.get("engine"), budget, bool(meta.get("fresh")))


def curve_rows(runs: list[LoadedRun]) -> list[dict]:
    """One row per (language, mode, relation, budget): what the same engine scores as its budget grows."""
    engines = {run.engine for run in runs if run.engine}
    if len(engines) > 1:
        raise ValueError(f"a budget curve is one engine at several budgets; got {sorted(engines)}")
    seen: dict[int | None, Path] = {}
    for run in runs:
        if run.budget in seen:
            raise ValueError(f"{run.path} and {seen[run.budget]} are both at budget {budget_label(run.budget)}")
        seen[run.budget] = run.path
    rows = [{**row, "budget": run.budget} for run in runs for row in scip_rows(run.cells)]
    rows.sort(key=lambda r: (r["language"], r["mode"], r["relation"], r["budget"] or 0))
    return rows


def paired_entry(run: Path, base: LoadedRun, rule: paired.Measurability) -> dict:
    head = load_run(str(run))
    return {
        "base": base.path.name,
        "head": head.path.name,
        "budgets": (base.budget, head.budget),
        "result": paired.compare_runs(base.path, head.path, rule),
        "complete_basis": COUNTING_BASIS,
    }


LISTED_PAIR = ("language", "mode", "kind", "repo", "commit", "from", "to")


def incomplete_complete_report(scip: list[dict], relations: list[dict]) -> dict | None:
    """The incomplete-complete count of the cells and every truth pair it is made of; None where no cell was counted."""
    counted = [row["incomplete_complete"] for row in scip if row["incomplete_complete"] is not None]
    if not counted:
        return None
    listing = [
        {**{key: pair.get(key) for key in LISTED_PAIR}, "commit": str(pair.get("commit"))[:10]}
        for pair in relations
        if pair.get("incomplete_complete")
    ]
    return {"count": sum(counted), "basis": COUNTING_BASIS, "listing": listing}


def _covered_by_count(answer: dict) -> int:
    return answer.get("covered_by_count", answer["missing"] - answer["silent"])


def _unverified_reasons(answer: dict) -> list[str]:
    reasons = list(answer.get("unverified") or [])
    if _covered_by_count(answer) and COUNT_ONLY_COVER not in reasons:
        reasons.append(COUNT_ONLY_COVER)
    return reasons


def _answer_key(answer: dict) -> tuple:
    return tuple(answer[field] for field in ("repo", "language", "commit", "mode"))


def _named_uncapped(answer: dict, twins: list[dict]) -> bool:
    """The one uncapped answer to the same question can be read and names every definition this one lost."""
    lost = {definition["target"] for definition in answer["definitions"]}
    return (
        len(twins) == 1
        and not _unverified_reasons(twins[0])
        and not lost & {definition["target"] for definition in twins[0]["definitions"]}
    )


def silent_loss_report(
    answers: list[dict], budget: int | None = None, cells: list[dict] = (), uncapped: list[dict] = ()
) -> dict | None:
    """The silent-loss rows of a run per (language, mode) and every missing definition, with the answer's `unnamed_omitted`
    beside it; None where the run kept no such rows. `budget` is the run's; the report keeps it beside `missing` so a count is
    never read without the budget that made it. A row with an `unverified` reason or a count-only cover proves no zero, unless
    the round's `uncapped` answer to the same question names each definition the count covers: the budget shed them, then.
    Each group carries the `cells` the run scored in it: answers with no cell behind them measured nothing."""
    if not answers:
        return None
    groups: dict[tuple[str, str], Counter] = defaultdict(Counter)
    scored = Counter((cell["language"], cell["mode"]) for cell in cells)
    listing = []
    unverified: Counter = Counter()
    twins: dict[tuple, list[dict]] = defaultdict(list)
    for answer in uncapped:
        twins[_answer_key(answer)].append(answer)
    named = 0
    for answer in answers:
        total = groups[(answer["language"], answer["mode"])]
        total["cells"] = scored[(answer["language"], answer["mode"])]
        covered = _covered_by_count(answer)
        for field in ("missing", "unnamed_omitted", "silent"):
            total[field] += answer[field]
        total["covered_by_count"] += covered
        total["cap_hit"] += bool(answer.get("cap_hit"))
        total["answers"] += 1
        total["answers_losing"] += answer["missing"] > 0
        reasons = _unverified_reasons(answer)
        if COUNT_ONLY_COVER in reasons and _named_uncapped(answer, twins[_answer_key(answer)]):
            reasons.remove(COUNT_ONLY_COVER)
            named += covered
        unverified.update(reasons)
        listing += [
            {
                "language": answer["language"],
                "repo": answer["repo"],
                "commit": answer["commit"][:10],
                "target": lost["target"],
                "in_file": lost["entries_in_file"],
                "named_alike": lost["entries_named_alike"],
                "answer_missing": answer["missing"],
                "unnamed_omitted": answer["unnamed_omitted"],
                "covered_by_count": covered,
                "answer_silent": answer["silent"],
            }
            for lost in answer["definitions"]
        ]
    return {
        "budget": budget,
        "answers": len(answers),
        "missing": sum(total["missing"] for total in groups.values()),
        "unnamed_omitted": sum(a["unnamed_omitted"] for a in answers if a["missing"]),
        "covered_by_count": sum(total["covered_by_count"] for total in groups.values()),
        "named_uncapped": named,
        "silent": sum(total["silent"] for total in groups.values()),
        "cap_hit": sum(total["cap_hit"] for total in groups.values()),
        "unverified": dict(sorted(unverified.items())),
        "groups": [{"language": language, "mode": mode, **dict(total)} for (language, mode), total in sorted(groups.items())],
        "listing": listing,
    }


def is_measured(commit: dict) -> bool:
    """A commit whose impact answer was an error is tried and unmeasured, whatever its status says."""
    return commit.get("status") == "measured" and not commit.get("impact_error")


def completeness_rows(indexes: list[dict], commits: list[dict]) -> list[dict]:
    by_repo: dict[str, list[dict]] = defaultdict(list)
    for entry in indexes:
        by_repo[entry["repo"]].append(entry)
    excluded: Counter = Counter(c["repo"] for c in commits if not is_measured(c))
    measured: Counter = Counter(c["repo"] for c in commits if is_measured(c))
    rows = []
    for repo, entries in sorted(by_repo.items()):
        ok = [e for e in entries if e["ok"]]
        reasons = Counter(e["reason"].split(":")[0] for e in entries if not e["ok"])
        rows.append(
            {
                "repo": repo,
                "snapshots": len(entries),
                "indexed_ok": len(ok),
                "indexed_share": _ratio(len(ok), len(entries)),
                "mean_file_ratio": _ratio(sum(e["completeness"]["file_ratio"] for e in ok), len(ok)),
                "mean_resolved_ratio": _ratio(sum(e["completeness"]["resolved_ratio"] for e in ok), len(ok)),
                "failures": dict(reasons),
                "commits_measured": measured[repo],
                "commits_excluded": excluded[repo],
            }
        )
    return rows


def lane_rows(commits: list[dict], languages: dict[str, str]) -> list[dict]:
    """Per language, the commits that ended measured over every commit the round tried: the denominator a lane is judged by."""
    total: Counter = Counter()
    measured: Counter = Counter()
    for commit in commits:
        language = languages.get(commit["repo"], commit.get("language", "unknown"))
        total[language] += 1
        measured[language] += is_measured(commit)
    return [
        {
            "language": language,
            "commits_measured": measured[language],
            "commits_total": total[language],
            "measured_share": measured[language] / total[language],
        }
        for language in sorted(total)
    ]


def harness_rows(records: list[dict]) -> dict[str, list[dict]]:
    """The YAML corpus report (`diffctx.oracle-report.v1`): per case, `targets` rows of {target, relation, tp, fp, fn}."""
    cases: dict[tuple, Counter] = defaultdict(Counter)
    relations: dict[tuple, Counter] = defaultdict(Counter)
    for case in records:
        mode, language = case.get("mode", "?"), case.get("language", "?")
        total = cases[(mode, language)]
        total["cases"] += 1
        total[f"state:{case.get('state', '?')}"] += 1
        missed = 0
        for target in case.get("targets") or []:
            row = relations[(mode, language, target.get("relation", "?"))]
            for field in ("tp", "fp", "fn"):
                row[field] += target.get(field, 0)
            missed += target.get("fn", 0)
        total["false_complete_negatives"] += bool(case.get("empty") and not case.get("disclosed") and missed > 0)
        total["absence_claims"] += _count(case.get("absence_claims"))
        total["kind_mismatches"] += _count(case.get("kind_mismatches"))
    return {
        "cases": [
            {
                "tier": TIERS.get(language, 3),
                "mode": mode,
                "language": language,
                "cases": t["cases"],
                "states": {k.split(":", 1)[1]: v for k, v in t.items() if k.startswith("state:")},
                "false_complete_negatives": t["false_complete_negatives"],
                "absence_claims": t["absence_claims"],
                "kind_mismatches": t["kind_mismatches"],
            }
            for (mode, language), t in sorted(cases.items())
        ],
        "relations": [
            {
                "tier": TIERS.get(language, 3),
                "mode": mode,
                "language": language,
                "relation": relation,
                "tp": t["tp"],
                "fp": t["fp"],
                "fn": t["fn"],
                "precision": _ratio(t["tp"], t["tp"] + t["fp"]),
                "recall": _ratio(t["tp"], t["tp"] + t["fn"]),
            }
            for (mode, language, relation), t in sorted(relations.items())
        ],
    }


def _count(value: object) -> int:
    if isinstance(value, list):
        return len(value)
    return int(value) if isinstance(value, int | float) else 0


def outcome_summary(records: list[dict]) -> dict:
    states = Counter(r.get("state", "?") for r in records)
    return {
        "total": len(records),
        "states": dict(states),
        "false_complete_negatives": sum(bool(r.get("false_complete_negative")) for r in records),
        "failing": sorted(r.get("name", "?") for r in records if r.get("state") == "fail"),
    }


def ac5_totals(path: Path) -> dict:
    """The AC5 scorer's `totals.json`: the facts found of those expected, and the share of answer rows that are noise."""
    totals = json.loads(path.read_text(encoding="utf-8"))["all"]
    recall = totals["recall"]["all"]
    return {"found": recall["found"], "total": recall["total"], "noise_share": totals["noise"]["share"]}


Observation = tuple[str, object, str]  # source, value, what the number is made of


def answered_without_cells(groups: list[dict]) -> list[Observation]:
    """A language and mode the engine answered for and the oracle scored nothing of: its tree held no definitions, so
    the zeros beside it (missing, silent, false fold) count nothing. One line for each such group, else one passing line."""
    bare = [g for g in groups if g["answers"] and not g.get("cells")]
    return [
        (f"{g['language']} {g['mode']}", g["answers"], f"{g['answers']} answers and no cell: nothing was scored against them")
        for g in bare
    ] or [("answered groups", 0, f"{len(groups)} groups, each with cells")]


def observations(report: dict, states: list[cellstate.CellState], gates: dict[str, Threshold]) -> dict[str, list[Observation]]:
    """What this run measured for each gate; a gate with no entry here had no input."""
    seen: dict[str, list[Observation]] = defaultdict(list)
    if report["scip"]:
        seen["safety.false_fold"].append(("oracle cells", sum(r["false_fold"] for r in report["scip"]), ""))
    if report.get("incomplete_complete"):
        found = report["incomplete_complete"]
        seen["safety.incomplete_complete"].append(
            ("oracle cells", found["count"], f"{len(found['listing'])} pairs listed; {COUNTING_BASIS}")
        )
    if report.get("silent_loss"):
        found = report["silent_loss"]
        covered = _covered_by_count(found)
        detail = (
            f"{found['missing']} definitions missing from {found['answers']} answers, "
            f"{covered} of them covered only by an answer's count of definitions it shed unnamed"
        )
        detail += f", {found.get('named_uncapped')} of those named by the uncapped answer" * bool(found.get("named_uncapped"))
        unverified = found.get("unverified") or {}
        detail += f"; unverified: {_reasons_text(unverified)}" * bool(unverified)
        seen["safety.silent_loss"].append(("oracle answers", found["silent"], detail))
        if (found.get("budget") or 0) >= UNCAPPED_BUDGET:
            detail = f"{found['missing']} definitions missing from {found['answers']} answers at the uncapped budget"
            detail += f"; {found.get('cap_hit')} answers hit a cap" * bool(found.get("cap_hit"))
            seen["safety.missing_uncapped"].append(("oracle answers", found["missing"], detail))
    seen["coverage.answered_groups_without_cells"] += answered_without_cells((report.get("silent_loss") or {}).get("groups", []))
    for row in report["index_completeness"]:
        seen["coverage.indexed_share"].append(
            (row["repo"], row["indexed_share"], f"{row['indexed_ok']}/{row['snapshots']} snapshots indexed")
        )
    for lane in report["lanes"]:
        found = f"{lane['commits_measured']}/{lane['commits_total']} commits measured"
        seen["coverage.measured_share"].append((lane["language"], lane["measured_share"], found))
    impact = ((report.get("bench") or {}).get("all") or {}).get("impact") or {}
    if impact.get("p95") is not None:
        seen["speed.impact_p95_seconds"].append(("bench", impact["p95"], f"{impact.get('n')} runs"))
    for entry in report["paired"]:
        found = entry["result"]["measurability"]
        source = f"{entry['head']} against {entry['base']}"
        counts = f"{found['measured']} of {found['cells']} cells measured"
        widest = f"widest decided interval {found['widest']}; {found['unmeasured']} cells judged on the safety rows alone"
        seen["measurability.interval_width"].append((source, counts, widest))
        seen["measurability.lower_bound"].append((source, found["lowest"], "; ".join(found["failing"])))
    for gate, found in cellstate.observations(states, gates).items():
        seen[gate] += found
    ac5 = report.get("ac5")
    if ac5:
        head, base = ac5["head"], ac5["base"]
        seen["ac5.noise"].append(("head", head["noise_share"], f"{head['noise_share']:.1%} of answer rows"))
        if base:
            same = head["total"] == base["total"]
            detail = f"head {head['found']}/{head['total']}, recomputed base {base['found']}/{base['total']}"
            detail += "" if same else "; the two runs scored different materials"
            seen["ac5.head_not_below_recomputed_base"].append(
                ("head against base", same and head["found"] >= base["found"], detail)
            )
    return seen


INFORMATIONAL = frozenset({"measurability.interval_width"})  # it sorts cells into measured or not and can never fail


NOT_MEASURED = "not measured"
NOT_DECIDED = "not decided: no fresh mark"
UNVERIFIED = "unverified"  # data are missing: no pass, no loss, and no zero-loss claim


def _reasons_text(reasons: dict[str, int]) -> str:
    return ", ".join(f"{reason} x{count}" for reason, count in reasons.items())


def unverified_gates(report: dict) -> set[str]:
    """The loss gates whose zero would rest on missing data. A count-only cover leaves `missing` itself known, and so does a
    cap: what it sheds is counted as missing, or is callers of a definition the answer names."""
    found = report.get("silent_loss")
    if not found:
        return set()
    unverified = found.get("unverified") or {}
    unknown = any(reason != COUNT_ONLY_COVER for reason in unverified)
    return {gate for gate, blocked in (("safety.silent_loss", bool(unverified)), ("safety.missing_uncapped", unknown)) if blocked}


def _status(gate: Threshold, value: object, fresh: bool, unverified: bool = False) -> str:
    if value is None:
        return NOT_MEASURED
    if not fresh and gate.gate.startswith("safety."):
        return NOT_DECIDED
    if unverified and value == 0:
        return UNVERIFIED
    if gate.gate.startswith("coverage."):
        return "pass" if holds(gate, value) else NOT_MEASURED  # a thin lane is no pass and no failure of the engine
    if gate.gate in INFORMATIONAL:
        return "info"
    if gate.op == "read":
        return "read"
    return "pass" if holds(gate, value) else "fail"


def verdict_lines(report: dict, gates: dict[str, Threshold], states: list[cellstate.CellState]) -> list[dict]:
    """One line per observation of each threshold, one `not measured` line for a threshold with no input; a safety row of a run without the fresh mark is not decided."""
    seen = observations(report, states, gates)
    unverified = unverified_gates(report)
    return [
        {
            "gate": gate.gate,
            "source": source,
            "status": _status(gate, value, report["fresh"], gate.gate in unverified),
            "value": value,
            "limit": limit_text(gate),
            "detail": detail,
        }
        for gate in gates.values()
        for source, value, detail in seen.get(gate.gate) or [("", None, "")]
    ]


SCIP_COLUMNS = [
    ("Tier", "tier"),
    ("Language", "language"),
    ("Mode", "mode"),
    ("Relation", "relation"),
    ("Truth", "truth"),
    ("Precision", "precision"),
    ("Recall", "recall"),
    ("Affected", "truth_affected"),
    ("Recall (affected)", "recall_affected"),
    ("Recall+cand.", "recall_with_candidates"),
    ("Abstention", "abstention_share"),
    ("FCN", "false_complete_negatives"),
    ("Incompl. compl.", "incomplete_complete"),
    ("Folded", "folded"),
    ("False fold", "false_fold"),
    ("Weak/answer", "weak_per_answer"),
    ("Kind mism.", "kind_mismatches"),
]
CURVE_COLUMNS = [
    ("Language", "language"),
    ("Mode", "mode"),
    ("Relation", "relation"),
    ("Budget", "budget_label"),
    ("Truth", "truth"),
    ("Recall", "recall"),
    ("Precision", "precision"),
    ("FCN", "false_complete_negatives"),
    ("Abstention", "abstention_share"),
]
PAIRED_COLUMNS = [
    ("Language", "language"),
    ("Mode", "mode"),
    ("Relation", "relation"),
    ("Commits", "commits"),
    ("Sites", "truth"),
    ("Head P", "head_precision"),
    ("Head R", "head_recall"),
    ("Precision", "precision_text"),
    ("Recall", "recall_text"),
    ("Recall (affected)", "recall_affected_text"),
    ("FCN", "fcn_text"),
    ("False fold", "false_fold_head"),
    ("State", "state"),
    ("Flag", "flag"),
]
INCOMPLETE_COLUMNS = [
    ("Language", "language"),
    ("Mode", "mode"),
    ("Relation", "kind"),
    ("Repo", "repo"),
    ("Commit", "commit"),
    ("Definition", "to"),
    ("Truth site missing from the answer", "from"),
]
SILENT_GROUP_COLUMNS = [
    ("Language", "language"),
    ("Mode", "mode"),
    ("Answers", "answers"),
    ("With a missing definition", "answers_losing"),
    ("Missing", "missing"),
    ("Unnamed omitted", "unnamed_omitted"),
    ("Covered by count", "covered_by_count"),
    ("Silent", "silent"),
    ("Cap hit", "cap_hit"),
]
SILENT_LISTING_COLUMNS = [
    ("Language", "language"),
    ("Repo", "repo"),
    ("Commit", "commit"),
    ("Definition missing from the answer", "target"),
    ("Entries in its file", "in_file"),
    ("Entries named alike", "named_alike"),
    ("Missing in the answer", "answer_missing"),
    ("Unnamed omitted", "unnamed_omitted"),
    ("Covered by count", "covered_by_count"),
    ("Silent in the answer", "answer_silent"),
]
SMALL_COLUMNS = [("From", "from"), ("To", "to"), ("Kind", "kind"), ("Commit", "commit"), ("Base", "base"), ("Head", "head")]
ADJUDICATION_COLUMNS = [
    ("Language", "language"),
    ("Adjudicated", "total"),
    ("SCIP confirmed", "confirmed"),
    ("Relabelled", "relabelled"),
    ("Refuted", "refuted"),
    ("Unresolved", "unresolved"),
]
COMPLETENESS_COLUMNS = [
    ("Repo", "repo"),
    ("Snapshots", "snapshots"),
    ("Indexed", "indexed_ok"),
    ("Indexed share", "indexed_share"),
    ("File ratio", "mean_file_ratio"),
    ("Resolved ratio", "mean_resolved_ratio"),
    ("Failures", "failures"),
    ("Commits measured", "commits_measured"),
    ("Commits excluded", "commits_excluded"),
]
LANE_COLUMNS = [
    ("Language", "language"),
    ("Commits measured", "commits_measured"),
    ("Commits tried", "commits_total"),
    ("Measured share", "measured_share"),
]
HARNESS_CASE_COLUMNS = [
    ("Tier", "tier"),
    ("Mode", "mode"),
    ("Language", "language"),
    ("Cases", "cases"),
    ("States", "states"),
    ("FCN", "false_complete_negatives"),
    ("Absence claims", "absence_claims"),
    ("Kind mism.", "kind_mismatches"),
]
HARNESS_RELATION_COLUMNS = [
    ("Tier", "tier"),
    ("Mode", "mode"),
    ("Language", "language"),
    ("Relation", "relation"),
    ("TP", "tp"),
    ("FP", "fp"),
    ("FN", "fn"),
    ("Precision", "precision"),
    ("Recall", "recall"),
]


def _signed(value: float | None) -> str:
    return "n/a" if value is None else f"{value:+.3f}"


def _change(metric: dict) -> str:
    """`base → head, Δ [low, high]`: the point change with the interval the bootstrap put around it."""
    interval = "" if metric["low"] is None else f" [{_signed(metric['low'])}, {_signed(metric['high'])}]"
    ends = ("n/a" if metric[side] is None else str(metric[side]) for side in ("base", "head"))
    return f"{' → '.join(ends)}, Δ{_signed(metric['delta'])}{interval}"


def _flag(row: dict) -> str:
    marks = [f"{name} {row[name]['verdict'].upper()}" for name in paired.METRICS if row[name]["verdict"]]
    failing = [f"{name} FAILS" for name in row["failing"]]
    return ", ".join(
        [*failing, *marks, *(["read rows"] if row["small"] else []), *(["TRUTH DIFFERS"] if row["truth_differs"] else [])]
    )


def render_paired(entry: dict) -> list[str]:
    result = entry["result"]
    parts = ["", f"## Paired bootstrap: {entry['head']} against {entry['base']}", ""]
    parts.append(
        f"Commits answered by both runs: impact {result['commits']['impact']}, symbol {result['commits']['symbol']}; dropped "
        f"(answered by one run only) base {result['dropped']['base']}, head {result['dropped']['head']}. "
        f"{paired.RESAMPLES} resamples over commits, seed {paired.SEED}, 95 % percentile interval, which needs {paired.MIN_COMMITS}+ "
        f"commits. Groups are not corrected for multiple comparisons."
    )
    rule = result["measurability"]
    parts.append(
        f"A cell is measured when its precision and recall intervals are at most {rule['width_max']} wide; a measured cell "
        f"fails when the lower bound of a measured interval is under {rule['lower_min']}. An unmeasured cell is judged on the "
        f"safety rows alone. WORSE and BETTER only say the whole interval lies below or above 0."
    )
    if entry["budgets"][0] != entry["budgets"][1]:
        parts += ["", f"**The runs used different budgets** (base {entry['budgets'][0]}, head {entry['budgets'][1]})."]
    rows = [
        {**row, "head_precision": row["precision"]["head"], "head_recall": row["recall"]["head"],
            "precision_text": _change(row["precision"]), "recall_text": _change(row["recall"]),
            "recall_affected_text": _change(row["recall_affected"]),
         "fcn_text": f"{row['fcn_base']} → {row['fcn_head']}", "flag": _flag(row)}
        for row in result["rows"]
    ]  # fmt: skip
    parts += ["", table_of(PAIRED_COLUMNS, rows, "No paired cells."), ""]
    parts.append(
        f"Cells: {rule['cells']}, measured {rule['measured']} (failing {len(rule['failing'])}), unmeasured {rule['unmeasured']}. "
        f"Failing: {'; '.join(rule['failing']) or 'none'}."
    )
    if result["small"]:
        parts += ["", f"### Relations with truth under {paired.SMALL_TRUTH}, row by row", ""]
        groups: dict[tuple, list[dict]] = defaultdict(list)
        for item in result["small"]:
            groups[(item["language"], item["mode"], item["kind"])].append(item)
        for (language, mode, kind), items in groups.items():
            parts += [f"**{language} {mode} {kind}** ({len(items)} rows)", "", table_of(SMALL_COLUMNS, items, ""), ""]
    return parts


def table_of(columns: list[tuple[str, str]], rows: list[dict], empty: str) -> str:
    if not rows:
        return empty
    return table([name for name, _ in columns], [[row.get(key) for _, key in columns] for row in rows])


def render_verdict(lines: list[dict]) -> list[str]:
    rows = [
        [
            line["gate"],
            line["source"],
            "n/a" if line["value"] is None else line["value"],
            line["limit"],
            line["status"].upper(),
            line["detail"],
        ]
        for line in lines
    ]
    failed = [line["gate"] for line in lines if line["status"] == "fail"]
    summary = f"Failing: {', '.join(failed)}." if failed else "No threshold fails; NOT MEASURED lines had no input in this run."
    thin = [
        f"{line['source']} ({line['detail']})"
        for line in lines
        if line["gate"].startswith("coverage.") and line["status"] == NOT_MEASURED and line["value"] is not None
    ]
    summary += f" Below the coverage floor, so not measured: {'; '.join(thin)}." * bool(thin)
    summary += " Safety rows of a run without the fresh mark decide nothing." * any(
        line["status"] == NOT_DECIDED for line in lines
    )
    return ["", "## Verdict", "", table(["Gate", "Source", "Value", "Limit", "Verdict", "Numbers"], rows), "", summary]


def render_safety_listings(report: dict) -> list[str]:
    parts: list[str] = []
    found = report.get("incomplete_complete")
    if found:
        parts += ["", "## Incomplete complete: the answer is complete for a definition and relation, a truth site is missing", ""]
        parts += [f"{found['count']} truth pairs, by cell above (Incompl. compl.); {found['basis']}. Every pair:", ""]
        parts += [table_of(INCOMPLETE_COLUMNS, found["listing"], "No pair listed (run without relations.jsonl).")]
    silent = report.get("silent_loss")
    if silent:
        parts += ["", "## Silent loss: a changed definition the answer does not mention", ""]
        parts.append(
            f"{silent['missing']} definitions missing from {silent['answers']} answers at budget {budget_label(silent['budget'])}; "
            "an answer's silent count is its missing definitions less the ones it says it shed without naming (`unnamed omitted`), "
            f"never below 0: {silent['silent']} silent, {silent['covered_by_count']} covered by a count alone. "
            "Every missing definition is listed with what classifies it: an entry of its file or of its name under another "
            "key is an identity mismatch, none is an engine loss."
        )
        parts.append(
            f"Unverified, so no zero-loss claim: {_reasons_text(silent['unverified'])}."
            if silent["unverified"]
            else "Nothing unverified."
        )
        parts += ["", table_of(SILENT_GROUP_COLUMNS, silent["groups"], ""), ""]
        parts += [table_of(SILENT_LISTING_COLUMNS, silent["listing"], "No definition missing.")]
    if report.get("cells"):
        states = [cellstate.CellState(**state) for state in report["cells"]]
        parts += ["", "## Cell states (declared, then checked)", "", cellstate.render_table(states)]
    return parts


def render(report: dict) -> str:
    parts = [
        "# diffctx oracle report",
        *render_verdict(report["verdict"]),
        "",
        "## SCIP truth (raw), by tier, language, mode and relation",
        "",
    ]
    parts.append(table_of(SCIP_COLUMNS, report["scip"], "No scored cells."))
    parts += render_safety_listings(report)
    if report.get("scip_adjudicated") is not None:
        parts += [
            "",
            "## SCIP truth with the adjudicated overrides",
            "",
            f"{report['scip_adjudicated_note']} {COUNTING_BASIS}.",
            "",
        ]
        parts += [table_of(SCIP_COLUMNS, report["scip_adjudicated"], "No scored cells.")]
        parts += ["", "### SCIP against the adjudicated set", "", table_of(ADJUDICATION_COLUMNS, report["adjudication"], "")]
    if report.get("curve"):
        rows = [{**row, "budget_label": budget_label(row["budget"])} for row in report["curve"]]
        parts += ["", "## Budget curve (one engine, several budgets)", "", table_of(CURVE_COLUMNS, rows, "")]
    for entry in report.get("paired") or []:
        parts += render_paired(entry)
    parts += ["", "## Index completeness", "", table_of(COMPLETENESS_COLUMNS, report["index_completeness"], "No indexes.")]
    parts += ["", "## Lane coverage", "", table_of(LANE_COLUMNS, report["lanes"], "No commits.")]
    parts += ["", f"Changed definitions with no SCIP symbol (not scored): {report['unmapped_definitions']}."]
    if report.get("filtered_references"):
        parts += ["", f"SCIP references dropped by the truth filters (see filters.py): {report['filtered_references']}."]
    if report.get("harness"):
        harness = report["harness"]
        parts += ["", "## YAML corpus (harness report)", "", table_of(HARNESS_CASE_COLUMNS, harness["cases"], "")]
        parts += ["", table_of(HARNESS_RELATION_COLUMNS, harness["relations"], "")]
    for name, title in (("metamorphic", "Metamorphic suite"), ("faults", "Fault sweep")):
        summary = report.get(name)
        if summary:
            parts += ["", f"## {title}", ""]
            parts.append(
                f"{summary['total']} outcomes, states {summary['states']}, "
                f"false-complete-negatives {summary['false_complete_negatives']}, failing {summary['failing'] or 'none'}."
            )
    if report.get("bench"):
        rows = [
            [op, s.get("n"), s.get("p50"), s.get("p95"), s.get("max"), s.get("errors")]
            for op, s in report["bench"]["all"].items()
        ]
        parts += ["", "## Performance baseline (seconds)", "", table(["Operation", "n", "p50", "p95", "max", "errors"], rows)]
    return "\n".join(parts) + "\n"


def build(
    run: Path,
    harness: Path | None,
    metamorphic: Path | None,
    faults: Path | None,
    bench: Path | None,
    adjudicated: Path | None = None,
    curve: list[LoadedRun] | None = None,
    against: list[LoadedRun] | None = None,
    gates: dict[str, Threshold] | None = None,
    ac5_head: Path | None = None,
    ac5_base: Path | None = None,
    cell_facts: Path | None = None,
    uncapped: LoadedRun | None = None,
) -> dict:
    def optional(name: str) -> list[dict]:
        path = run / name
        return read_records(path) if path.exists() else []

    gates = load_gates() if gates is None else gates
    rule = paired.Measurability(gates["measurability.interval_width"].limit, gates["measurability.lower_bound"].limit)
    cells = optional("cells.jsonl")
    relations = optional("relations.jsonl")
    measured = load_run(str(run))
    if uncapped and ((uncapped.budget or 0) < UNCAPPED_BUDGET or uncapped.engine != measured.engine):
        raise SystemExit(f"{uncapped.path} is not this engine's run at the uncapped budget: it names nothing for {run}")
    scip = scip_rows(cells)
    report = {
        "scip": scip,
        "incomplete_complete": incomplete_complete_report(scip, relations),
        "silent_loss": silent_loss_report(
            read_json_lines(run / "silent_loss.jsonl"),
            measured.budget,
            cells,
            read_json_lines(uncapped.path / "silent_loss.jsonl") if uncapped else (),
        ),
        "index_completeness": completeness_rows(optional("indexes.jsonl"), optional("commits.jsonl")),
        "lanes": lane_rows(optional("commits.jsonl"), repo_languages()),
        "unmapped_definitions": len(optional("unmapped.jsonl")),
        "filtered_references": dict(sum((Counter(c.get("filtered", {})) for c in optional("commits.jsonl")), Counter())),
        "harness": harness_rows(read_records(harness)) if harness else None,
        "metamorphic": outcome_summary(read_records(metamorphic)) if metamorphic else None,
        "faults": outcome_summary(read_records(faults)) if faults else None,
        "bench": json.loads(bench.read_text(encoding="utf-8")) if bench else None,
        "curve": curve_rows(curve) if curve else None,
        "paired": [paired_entry(run, other, rule) for other in against or []],
        "fresh": load_run(str(run)).fresh,
        "ac5": {"head": ac5_totals(ac5_head), "base": ac5_totals(ac5_base) if ac5_base else None} if ac5_head else None,
        "scip_adjudicated": None,
        "adjudication": None,
    }
    verdicts = adjudication.load_verdicts(adjudicated) if adjudicated and adjudicated.is_dir() else {}
    if verdicts:
        rows = adjudication.apply_to_rows(relations, verdicts)
        report["scip_adjudicated"] = scip_rows(adjudication.cells_from_rows(rows, cells))
        report["scip_adjudicated_note"] = adjudication.LOWER_BOUND
        report["adjudication"] = adjudication.summary(verdicts, repo_languages())
    states = cellstate.classify(report["paired"], cellstate.load_facts(cell_facts), gates) if cell_facts else []
    report["cells"] = [vars(state) for state in states] if cell_facts else None
    report["verdict"] = verdict_lines(report, gates, states)
    return report


def gate_failures(lines: list[dict]) -> list[str]:
    """What stops a round that gates: a threshold that fails, a safety row nobody decided, a coverage floor not met."""
    return [
        f"{line['gate']} {line['source']}: {line['status']} ({line['detail'] or line['value']})"
        for line in lines
        if line["status"] == "fail"
        or (line["gate"].startswith("coverage.") and line["status"] != "pass")
        or (line["gate"].startswith("safety.") and line["status"] in (NOT_DECIDED, UNVERIFIED))
    ]


def repo_languages() -> dict[str, str]:
    from corpus import load_corpus

    return {repo.name: repo.language for repo in load_corpus().repos}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="report", description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--run", type=Path, default=Path("out/latest"), help="the measure.py output directory")
    parser.add_argument("--harness", type=Path)
    parser.add_argument("--metamorphic", type=Path)
    parser.add_argument("--faults", type=Path)
    parser.add_argument("--bench", type=Path)
    parser.add_argument("--adjudicated", type=Path, default=ROOT / "adjudicated", help="evidence-backed verdicts over SCIP truth")
    parser.add_argument(
        "--curve",
        action="append",
        type=load_run,
        metavar="DIR[@BUDGET]",
        help="a measure run of one engine at one budget (repeatable): adds the budget -> recall curve",
    )
    parser.add_argument(
        "--uncapped",
        type=load_run,
        metavar="DIR",
        help="the round's measure run at the uncapped budget: names the definitions --run only counts as shed",
    )
    parser.add_argument(
        "--against",
        action="append",
        type=load_run,
        metavar="DIR[@BUDGET]",
        help="a measure run on the same commits as --run (repeatable): adds the paired bootstrap of --run against it",
    )
    parser.add_argument(
        "--gates",
        type=lambda text: load_gates(Path(text)),
        metavar="FILE",
        help="the thresholds (default: gates.toml beside this file)",
    )
    parser.add_argument(
        "--cell-facts",
        type=Path,
        metavar="FILE",
        help=f"the engine's declared state of each cell ({cellstate.FACTS_SCHEMA}): adds the precise.* verdict lines and the "
        "cell-state table; without it those lines stay not measured",
    )
    parser.add_argument("--ac5-head", type=Path, help="the AC5 scorer's totals.json for the head")
    parser.add_argument("--ac5-base", type=Path, help="the same for the base, scored on the same material")
    parser.add_argument("--out", type=Path, help="directory for report.md and report.json (default: --run)")
    parser.add_argument("--gate", action="store_true", help="exit 1 when a threshold fails or a coverage floor is not met")
    options = parser.parse_args(argv)
    if options.cell_facts and not options.against:
        parser.error("--cell-facts needs --against: a cell is measured by a paired run")
    report = build(
        options.run,
        options.harness,
        options.metamorphic,
        options.faults,
        options.bench,
        options.adjudicated,
        options.curve,
        options.against,
        options.gates,
        options.ac5_head,
        options.ac5_base,
        options.cell_facts,
        options.uncapped,
    )
    out = options.out or options.run
    out.mkdir(parents=True, exist_ok=True)
    (out / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    (out / "report.md").write_text(render(report), encoding="utf-8")
    print(f"wrote {out / 'report.md'} and {out / 'report.json'}")
    stopped = gate_failures(report["verdict"]) if options.gate else []
    for reason in stopped:
        print(f"GATE: {reason}", file=sys.stderr)
    return 1 if stopped else 0


if __name__ == "__main__":
    raise SystemExit(main())
