#!/usr/bin/env python3
"""Write the evidence file of a release gate from the run that produced the reading.

    gate_evidence.py ci|identity-b|doors|oracle|holdout|mutations|channel-parity|precise --run ID [--out DIR]
    (precise: --run ID is repeatable, one per blind set of the same commit)
    gate_evidence.py soak --log PATH [--log PATH] --version V [--sha SHA] [--out DIR]

Every file carries `"sha"`, the run's `headSha`, and a field the run does not show is left out: the gate judging it
(`scripts/release_gate.py`, tables in `eval/oracle/release.toml`) then says "not measured" and never passes it. `--out`
defaults to `~/diffctx-evidence/evidence/<sha>/`. A blind round is read through its counters artifacts only: rows are
never downloaded.

`github` is the only thing that touches the network (the `gh` CLI); every writer is a function of what it returns.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tempfile
import time
from collections import Counter
from datetime import datetime
from pathlib import Path
from typing import Any

DEFAULT_REPO = "nikolay-e/diffctx"
ATTEMPTS = 3
EVIDENCE_ROOT = Path("~/diffctx-evidence/evidence").expanduser()
FAILED = {"failure", "cancelled", "timed_out", "startup_failure", "action_required", "stale"}
ANSI = re.compile(r"\x1b\[[0-9;]*m|\^\[\[[0-9;]*m")
STAMP = re.compile(r"^\d{4}-\d\d-\d\dT[\d:.]+Z ?")
RUNNING = re.compile(r"^\s*Running\s+(\S+)")
TEST_RESULT = re.compile(r"^test result: (\w+)\. (\d+) passed; (\d+) failed")
IDENTITY_LINE = re.compile(r"^identity/(\w+): (\d+) case\(s\) checked, (\d+) without an account, (\d+) violation\(s\)")
DOOR_RESULT = re.compile(
    r"^(?:\[gw\d+\]\s+\[\s*\d+%\]\s+)?(PASSED|FAILED|ERROR|SKIPPED)\s+tests/test_door_parity\.py::"
    r"|^tests/test_door_parity\.py::\S+\s+(PASSED|FAILED|ERROR|SKIPPED)\s*$"
)
CORPUS_ENV = re.compile(r"^\s*REQUESTED_CORPUS: *(\S*)")
INDEX_ONLY_ENV = re.compile(r"^\s*REQUESTED_INDEX_ONLY: *(\S*)")
LABELS_ENV = re.compile(r"^\s*LABELS: *(\[.*\])")
MUTATION_ROW = re.compile(r"^\|\s*(\w+)\s*\|\s*(\d+)\s*\|\s*(\d+)\s*\|\s*(\d+)\s*\|\s*(\d+)\s*\|\s*(\d+)\s*\|\s*(\d+)\s*\|\s*$")
HOOK_LINE_MIN_FIELDS = 11
ERROR_PREFIX = "error:"


class Github:
    """The few Actions calls the writers make, through the `gh` CLI the owner is signed in with."""

    def __init__(self, repo: str = DEFAULT_REPO) -> None:
        self.repo = repo

    def _gh(self, *args: str) -> str:
        """One call, tried three times: a log stream is cancelled by GitHub now and then."""
        for attempt in range(ATTEMPTS):
            done = subprocess.run(["gh", *args], capture_output=True, text=True, check=False)
            if not done.returncode:
                return done.stdout
            time.sleep(attempt * 3)
        raise SystemExit(f"gh {' '.join(args[:3])} failed: {done.stderr.strip()[:300]}")

    def run(self, run_id: int) -> dict[str, Any]:
        fields = "jobs,headSha,workflowName,status,conclusion,createdAt,event,headBranch"
        return json.loads(self._gh("run", "view", str(run_id), "-R", self.repo, "--json", fields))

    def job_log(self, job_id: int) -> str:
        return self._gh("run", "view", "--job", str(job_id), "-R", self.repo, "--log")

    def artifact_names(self, run_id: int) -> list[str]:
        out = self._gh("api", f"repos/{self.repo}/actions/runs/{run_id}/artifacts", "--paginate", "--jq", ".artifacts[].name")
        return [name for name in out.split() if name]

    def download(self, run_id: int, name: str, dest: Path) -> None:
        self._gh("run", "download", str(run_id), "-R", self.repo, "--name", name, "-D", str(dest))

    def runs(self, workflow: str) -> list[dict[str, Any]]:
        fields = "databaseId,conclusion,createdAt,headBranch,event,status"
        return json.loads(self._gh("run", "list", "-R", self.repo, "-w", workflow, "-L", "300", "--json", fields))


def log_lines(raw: str) -> list[tuple[str, str]]:
    """(step, text) per line of `gh run view --job J --log`: `job<TAB>step<TAB>timestamp text`, BOM and ANSI removed."""
    lines = []
    for line in raw.splitlines():
        parts = line.split("\t", 2)
        step, text = (parts[1], parts[2]) if len(parts) == 3 else ("", line)
        lines.append((step, ANSI.sub("", STAMP.sub("", text.lstrip("﻿")))))
    return lines


def texts(raw: str, step: str | None = None) -> list[str]:
    return [text for name, text in log_lines(raw) if step is None or name == step]


def jobs_named(run: dict[str, Any], pattern: str) -> list[dict[str, Any]]:
    return [job for job in run["jobs"] if re.fullmatch(pattern, job["name"])]


def first_job(run: dict[str, Any], pattern: str) -> dict[str, Any] | None:
    return next(iter(jobs_named(run, pattern)), None)


def passed(job: dict[str, Any]) -> bool:
    return job["conclusion"] == "success"


def ci(run: dict[str, Any], _github: Github) -> dict[str, Any]:
    jobs = run["jobs"]
    return {
        "workflow": run["workflowName"],
        "jobs": len(jobs),
        "failed": sum(job["conclusion"] in FAILED for job in jobs),
        "unfinished": sum(job["status"] != "completed" for job in jobs),
        "skipped": sum(job["conclusion"] == "skipped" for job in jobs),
    }


def cargo_results(lines: list[str]) -> list[tuple[str, int, int, str]]:
    """(binary, passed, failed, status) per test binary. Cargo prints a result line some lines after the next
    `Running` of a parallel run, so the two sequences pair by ordinal and only when they are equally long."""
    binaries = [m[1] for line in lines if (m := RUNNING.match(line))]
    results = [(m[1], int(m[2]), int(m[3])) for line in lines if (m := TEST_RESULT.match(line))]
    if len(binaries) != len(results):
        return []
    return [(name, ok, bad, status) for name, (status, ok, bad) in zip(binaries, results, strict=True)]


def identity_b(run: dict[str, Any], github: Github) -> dict[str, Any]:
    job = first_job(run, "Identity corpus")
    if job is None:
        return {}
    evidence: dict[str, Any] = {"rc": 0 if passed(job) else 1}
    lines = texts(github.job_log(job["databaseId"]))
    final = [m for line in lines if (m := TEST_RESULT.match(line))]
    if final:
        evidence["passed"], evidence["failed"] = int(final[-1][2]), int(final[-1][3])
    per_language = {m[1]: (int(m[2]), int(m[3]), int(m[4])) for line in lines if (m := IDENTITY_LINE.match(line))}
    if per_language:
        evidence["cases"] = sum(cases for cases, _, _ in per_language.values())
        evidence["without_account"] = sum(missing for _, missing, _ in per_language.values())
        evidence["violations"] = sum(violations for _, _, violations in per_language.values())
    return evidence


def hook_property_verdict(job: dict[str, Any], raw: str) -> dict[str, Any] | None:
    """Did `tests/hook_property.rs` run in this job and pass: None when the job does not hold the binary."""
    lines = texts(raw)
    names = [m[1] for line in lines if (m := RUNNING.match(line))]
    if not any(name.endswith("hook_property.rs") for name in names):
        return None
    paired = {name: (ok, bad, status) for name, ok, bad, status in cargo_results(lines)}
    ok, bad, status = paired.get(next(n for n in names if n.endswith("hook_property.rs")), (None, None, None))
    green = passed(job) and (bad is None or (bad == 0 and status == "ok"))
    return {"passed": green, "job": job["name"], "tests": ok}


def door_parity(raw: str) -> dict[str, int] | None:
    """Counts of the door-parity suite in a pytest log; None unless every case ran (a skip is not a result)."""
    counts = Counter(m[1] or m[2] for line in texts(raw) if (m := DOOR_RESULT.match(line)))
    if not counts[("PASSED")] or counts["SKIPPED"]:
        return None
    return {"passed": counts["PASSED"], "mismatches": counts["FAILED"] + counts["ERROR"]}


def doors(run: dict[str, Any], github: Github) -> dict[str, Any]:
    evidence: dict[str, Any] = {}
    sources: dict[str, Any] = {}
    for key, shards in (
        ("hook_property_bash3", r"Rust diffctx tests \(macos-latest, platform\)"),
        ("hook_property_bash5", r"Rust diffctx tests \(ubuntu-latest, \d+/\d+\)"),
    ):
        for job in jobs_named(run, shards):
            found = hook_property_verdict(job, github.job_log(job["databaseId"]))
            if found is not None:
                evidence[key] = found["passed"]
                sources[key] = {"job": found["job"], "tests": found["tests"]}
                break
    for job in jobs_named(run, r"test \(ubuntu-latest, 3\.12\)"):
        found = door_parity(github.job_log(job["databaseId"]))
        if found is not None:
            evidence["door_parity_mismatches"] = found["mismatches"]
            sources["door_parity"] = {"job": job["name"], "passed": found["passed"]}
    return {**evidence, "sources": sources}


def artifact_dir(github: Github, run_id: int, pattern: str, scratch: Path) -> Path | None:
    names = [name for name in github.artifact_names(run_id) if re.fullmatch(pattern, name)]
    if not names:
        return None
    for name in names:
        github.download(run_id, name, scratch / name)
    return scratch


def mutations(run: dict[str, Any], github: Github) -> dict[str, Any]:
    job = first_job(run, "verdict")
    if job is None:
        return {}
    evidence: dict[str, Any] = {"rc": 0 if passed(job) else 1}
    with tempfile.TemporaryDirectory(prefix="mutants-") as scratch:
        if artifact_dir(github, run["databaseId"], "verdict", Path(scratch)) is None:
            return evidence
        table = next(Path(scratch).rglob("verdict.md"), None)
        rows = {
            m[1]: tuple(map(int, m.groups()[1:]))
            for line in (table.read_text("utf-8").splitlines() if table else [])
            if (m := MUTATION_ROW.match(line))
        }
    if rows:
        survived = {pkg: missed + unjudged for pkg, (_, _, missed, _, _, unjudged) in rows.items()}
        evidence["killed"] = sum(caught for _, caught, *_ in rows.values())
        evidence["survived"] = sum(survived.values())
        evidence["timeouts"] = sum(timeout for _, _, _, timeout, *_ in rows.values())
        evidence["unjudged"] = sum(unjudged for *_, unjudged in rows.values())
        evidence["decide_survivors"] = survived.get("answer")
        evidence["occurrence_survivors"] = survived.get("occurrence")
    return {key: value for key, value in evidence.items() if value is not None}


def channel_parity(run: dict[str, Any], github: Github) -> dict[str, Any]:
    job = first_job(run, "Every channel serves the released version")
    if job is None:
        return {}
    lines = log_lines(github.job_log(job["databaseId"]))
    evidence: dict[str, Any] = {}
    versions = [m[1] for _, text in lines if (m := re.match(r"expecting (\S+) everywhere", text))]
    if versions:
        evidence["version"] = versions[-1]
    probes = [text for step, text in lines if step == "Probe every channel" and re.match(r"(ok|FAIL) ", text)]
    if probes:
        evidence["channels"] = len(probes)
        evidence["mismatched"] = sum(text.startswith("FAIL") for text in probes)
    return evidence


def oracle_inputs(github: Github, run: dict[str, Any]) -> dict[str, Any]:
    """The corpus, blindness and index-only mark of an oracle run, from the Plan job's env block."""
    job = first_job(run, "Plan")
    if job is None:
        return {}
    lines = texts(github.job_log(job["databaseId"]))
    corpus = next((m[1] for line in lines if (m := CORPUS_ENV.search(line))), "")
    index_only = next((m[1] for line in lines if (m := INDEX_ONLY_ENV.search(line))), "") == "true"
    labels = next((json.loads(m[1]) for line in lines if (m := LABELS_ENV.search(line))), [])
    for label in labels:
        if label == "oracle:index-seeds":
            index_only = True
        if m := re.fullmatch(r"oracle:(seed-\d+)", label):
            corpus = f"seeds/{m[1]}.toml"
    return {"set": Path(corpus or "corpus.toml").stem, "index_only": index_only}


def first_run(github: Github, run: dict[str, Any], run_id: int, corpus: str) -> bool:
    """No earlier oracle run of this corpus, on any ref, measured and succeeded."""
    for earlier in github.runs("oracle.yml"):
        if earlier["databaseId"] == run_id or earlier["createdAt"] >= run["createdAt"] or earlier["conclusion"] != "success":
            continue
        inputs = oracle_inputs(github, github.run(earlier["databaseId"]))
        if inputs and inputs["set"] == corpus and not inputs["index_only"]:
            return False
    return True


def report_payload(budget_dir: Path, label: str) -> dict[str, Any] | None:
    """`<budget>/report.json` of a measured round, or the counters-only verdict of a blind one."""
    full = next((path for path in budget_dir.rglob("report.json") if path.parent.name == label), None)
    if full is not None:
        return json.loads(full.read_text("utf-8"))
    blind = next(budget_dir.rglob("blind.json"), None)
    counters = json.loads(blind.read_text("utf-8")).get("budgets", {}).get(label) if blind else None
    return {**counters, "blind": True} if counters else None


def oracle_files(github: Github, run: dict[str, Any], run_id: int, prefix: str) -> dict[str, Any]:
    files: dict[str, Any] = {}
    with tempfile.TemporaryDirectory(prefix="oracle-") as scratch:
        if artifact_dir(github, run_id, r"oracle-report-.*", Path(scratch)) is None:
            return files
        for label in ("default", "uncapped"):
            payload = report_payload(Path(scratch), label)
            if payload is not None:
                files[f"{prefix}-{label}/report.json"] = payload
                files[f"{prefix}-{label}/sha"] = run["headSha"] + "\n"
    return files


def oracle(run: dict[str, Any], github: Github, run_id: int) -> dict[str, Any]:
    if oracle_inputs(github, run).get("index_only"):
        raise SystemExit(f"run {run_id} only built indexes: it measured nothing")
    files = oracle_files(github, run, run_id, "oracle")
    if any(isinstance(value, dict) and value.get("blind") for value in files.values()):
        raise SystemExit(f"run {run_id} is a blind round: its reading is the holdout gate's")
    return files


def holdout(run: dict[str, Any], github: Github, run_id: int) -> dict[str, Any]:
    inputs = oracle_inputs(github, run)
    if inputs.get("index_only"):
        raise SystemExit(f"run {run_id} only built indexes: it measured nothing")
    files = oracle_files(github, run, run_id, "holdout")
    if inputs:
        files["holdout.json"] = {"set": inputs["set"], "first_run": first_run(github, run, run_id, inputs["set"]), "run": run_id}
    return files


PRECISE_N_MIN = 300  # `[precise.cells] n_min` of release.toml: a cell enters at this many absence answers and no false one
PRECISE_NUMERATOR = 3  # `upper_bound_numerator`: the bound is this over `n`
PRECISE_BUDGET = "uncapped"  # n and recall are read where the cap abstains nothing; a false answer at any budget counts


def precise_tally(files: list[Path]) -> dict[tuple[str, str], Counter]:
    """Per (language, relation) the absence answers and truth found at the uncapped budget, the false absences at every one."""
    cells: dict[tuple[str, str], Counter] = {}
    for file in files:
        budget = file.name.partition("-")[0]
        for relation in json.loads(file.read_text("utf-8")).get("relations", []):
            total = cells.setdefault((relation["language"], relation["relation"]), Counter())
            total["false"] += relation.get("false_absences", 0)
            if budget == PRECISE_BUDGET:
                total.update({field: relation.get(field, 0) for field in ("absences", "truth", "tp")})
    return cells


def precise_cells(tally: dict[tuple[str, str], Counter], data: list[str]) -> list[dict[str, Any]]:
    """The cells that enter: no false absence among at least `PRECISE_N_MIN`. `recall` is left out where no truth site was seen."""
    entered = []
    for (language, relation), total in sorted(tally.items()):
        n = total["absences"]
        if total["false"] or n < PRECISE_N_MIN:
            continue
        cell: dict[str, Any] = {
            "language": language,
            "relation": relation,
            "n": n,
            "false": 0,
            "upper_bound": PRECISE_NUMERATOR / n,
            "data": data,
        }
        if total["truth"]:
            cell["recall"] = round(total["tp"] / total["truth"], 3)
        entered.append(cell)
    return entered


def precise(run: dict[str, Any], github: Github, run_id: int, also: tuple[int, ...] = ()) -> dict[str, Any]:
    """`precise.json` from the `oracle-blind-*` counters of one or more rounds of one commit (seed-7 and seed-8 together).

    `cells` holds only the cells that enter PRECISE (`precise_cells`), which the gate then judges for recall, controls and
    the blind sets named in `data`; `shadow` lists every cell with its `n` and `false`, entered or not. `controls` stays
    unwritten: no counter knows the controls, so the gate reports them as not measured.
    """
    runs = [run, *(github.run(other) | {"databaseId": other} for other in also)]
    if len({r["headSha"] for r in runs}) > 1:
        raise SystemExit("the runs were built from more than one commit: their counters cannot be joined")
    sets: list[str] = []
    files: list[Path] = []
    payload: dict[str, Any] = {"cells": [], "run": run_id}
    if also:
        payload["runs"] = [r["databaseId"] for r in runs]
    with tempfile.TemporaryDirectory(prefix="blind-") as scratch:
        for index, each in enumerate(runs):
            inputs = oracle_inputs(github, each)
            sets += [inputs["set"]] if inputs else []
            if artifact_dir(github, each["databaseId"], r"oracle-blind-.*", Path(scratch) / str(index)) is not None:
                files += sorted((Path(scratch) / str(index)).rglob("*.json"))
        if sets:
            payload["data"] = sorted(set(sets))
        if not files:
            return {"precise.json": payload}
        totals: dict[str, Counter] = {}
        for file in files:
            for group in json.loads(file.read_text("utf-8")).get("groups", []):
                totals.setdefault(group["language"], Counter()).update(
                    {k: v for k, v in group.items() if isinstance(v, int) and not isinstance(v, bool)}
                )
        tally = precise_tally(files)
    payload["counters"] = {language: dict(total) for language, total in sorted(totals.items())}
    payload["cells"] = precise_cells(tally, payload.get("data", []))
    payload["shadow"] = [
        {"language": language, "relation": relation, "n": total["absences"], "false": total["false"]}
        for (language, relation), total in sorted(tally.items())
    ]
    return {"precise.json": payload}


def parse_hook_log(paths: list[Path], version: str) -> list[dict[str, Any]]:
    """The hook's own log, one line per fire: `ts session event verb range outcome <ms>ms repo call= roots= review= stop= version`.

    The hook decides `review` and `stop` where it decides the outcome; a line without them (a launcher's own error
    line, an older build) is no review.
    """
    fires = []
    for path in paths:
        for line in path.read_text("utf-8", errors="replace").splitlines():
            fields = line.split()
            if len(fields) < HOOK_LINE_MIN_FIELDS or not fields[0].isdigit() or not fields[6].endswith("ms"):
                continue
            if fields[-1] != version and not fields[-1].startswith(f"{version}+"):
                continue
            flags = dict(f.split("=", 1) for f in fields[8:-1] if "=" in f)
            fires.append(
                {
                    "ts": int(fields[0]),
                    "outcome": fields[5],
                    "repo": fields[7],
                    "review": flags.get("review") == "1",
                    "deadline": flags.get("stop") == "deadline",
                }
            )
    return fires


def soak(fires: list[dict[str, Any]], home: Path) -> dict[str, Any]:
    """Reviews are the fires that analysed a change (or tried to): the denominator the owner asked for.

    The hook flags each review and the reason it stopped early; a review that stopped at `deadline` counts as partial at
    the deadline. A working day is a Monday to Friday date with a review; an `error:*` outcome of any fire is a delivery
    break.
    """
    reviews = [f for f in fires if f["review"]]
    partial = [f for f in reviews if f["deadline"]]
    apps, worktrees = f"{home}/apps", f"{home}/.worktrees/apps"
    days = {datetime.fromtimestamp(f["ts"]).date() for f in reviews}
    per_repo: dict[str, Counter] = {}
    for f in reviews:
        if f["repo"] != "-":
            per_repo.setdefault(f["repo"], Counter())["reviews"] += 1
            per_repo[f["repo"]]["partial_deadline"] += f["deadline"]

    def under(repo: str, root: str) -> bool:
        return repo == root or repo.startswith(root + "/")

    return {
        "fires": len(fires),
        "reviews": len(reviews),
        "apps_reviews": sum(under(f["repo"], apps) for f in reviews),
        "apps_worktree_reviews": sum(under(f["repo"], worktrees) for f in reviews),
        "working_days": sum(day.weekday() < 5 for day in days),
        "days_with_reviews": len(days),
        "partial_deadline": len(partial),
        **({"partial_deadline_share": round(len(partial) / len(reviews), 4)} if reviews else {}),
        "delivery_breaks": sum(f["outcome"].startswith(ERROR_PREFIX) for f in fires),
        "outcomes": dict(Counter(f["outcome"] for f in fires).most_common()),
        "per_repo": [
            {"repo": repo, **dict(count)} for repo, count in sorted(per_repo.items(), key=lambda kv: (-kv[1]["reviews"], kv[0]))
        ],
    }


def git_sha(ref: str, repo: Path) -> str | None:
    done = subprocess.run(
        ["git", "-C", str(repo), "rev-parse", "--verify", "--quiet", f"{ref}^{{commit}}"],
        capture_output=True,
        text=True,
        check=False,
    )
    return done.stdout.strip() or None


RUN_WRITERS = {
    "ci": ci,
    "identity-b": identity_b,
    "doors": doors,
    "mutations": mutations,
    "channel-parity": channel_parity,
}
RUN_FILES = {
    "ci": "ci.json",
    "identity-b": "identity_b.json",
    "doors": "doors.json",
    "mutations": "mutations.json",
    "channel-parity": "channel_parity.json",
}
ROUND_WRITERS = {"oracle": oracle, "holdout": holdout, "precise": precise}


def written(out: Path, sha: str, files: dict[str, Any]) -> list[Path]:
    paths = []
    for name, content in files.items():
        path = out / name
        path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, dict):
            content = json.dumps({**content, "sha": sha}, indent=2, sort_keys=True) + "\n"
        path.write_text(content, encoding="utf-8")
        paths.append(path)
    return paths


def produce(gate: str, run_id: int, github: Github, also: tuple[int, ...] = ()) -> tuple[str, dict[str, Any]]:
    """The run's head sha and the files the gate reads, by path under the evidence directory. `also`: further runs of `precise`."""
    run = github.run(run_id)
    run["databaseId"] = run_id
    if gate in RUN_WRITERS:
        body = RUN_WRITERS[gate](run, github)
        run_fields = {"run": run_id, "run_conclusion": run["conclusion"]} if gate == "ci" else {"run": run_id}
        return run["headSha"], {RUN_FILES[gate]: {**run_fields, **body}}
    if gate == "precise":
        return run["headSha"], precise(run, github, run_id, also)
    return run["headSha"], ROUND_WRITERS[gate](run, github, run_id)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("gate", type=lambda name: name.replace("_", "-"), choices=[*RUN_WRITERS, *ROUND_WRITERS, "soak"])
    parser.add_argument("--run", type=int, action="append", help="the Actions run id (precise: one per blind set, same commit)")
    parser.add_argument("--out", type=Path, help="default: ~/diffctx-evidence/evidence/<sha>/")
    parser.add_argument("--repo", default=DEFAULT_REPO)
    parser.add_argument("--log", type=Path, action="append", default=[], help="soak: a hook log (repeatable, read in order)")
    parser.add_argument("--version", help="soak: the installed version the log lines carry, e.g. 2.0.0-rc.2")
    parser.add_argument("--sha", help="soak: the commit that version was built from (default: the tag v<version>)")
    parser.add_argument("--git-dir", type=Path, default=Path.cwd(), help="soak: a clone to resolve the tag in")
    options = parser.parse_args(argv)
    gate = options.gate
    if gate == "soak":
        if not (options.log and options.version):
            parser.error("soak needs --log and --version")
        sha = options.sha or git_sha(f"v{options.version}", options.git_dir)
        if not sha:
            parser.error(f"no tag v{options.version} here: pass --sha")
        files = {"soak.json": soak(parse_hook_log(options.log, options.version), Path.home()) | {"version": options.version}}
    else:
        if not options.run:
            parser.error(f"{gate} needs --run")
        if len(options.run) > 1 and gate != "precise":
            parser.error(f"{gate} reads one run")
        sha, files = produce(gate, options.run[0], Github(options.repo), tuple(options.run[1:]))
    out = options.out or EVIDENCE_ROOT / sha
    for path in written(out, sha, files):
        print(path)
    return 0 if files else 1


if __name__ == "__main__":
    sys.exit(main())
