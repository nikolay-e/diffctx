#!/usr/bin/env python3
"""Write the evidence file of a release gate from the run that produced the reading.

    gate_evidence.py ci|identity-b|doors|oracle|holdout|mutations|channel-parity --run ID [--out DIR]
    gate_evidence.py precise [--run ID ...] [--sha SHA] [--binary PATH] [--git-dir DIR] [--out DIR]
    (precise: --run ID is repeatable, one per blind set of the same commit; without one, --sha names the judged commit)
    gate_evidence.py soak --log PATH [--log PATH] --version V [--mcp-logs DIR ...] [--sha SHA] [--out DIR]
    gate_evidence.py ext --dir DIR [--sha SHA] [--out DIR]
    (ext: DIR holds the external-corpus harness output; the sha is the build its answers name)
    (oracle, holdout and precise take --sha and --ref: the run must have been made on that commit and branch)

Every file carries `"sha"`, the run's `headSha`, and a field the run does not show is left out: the gate judging it
(`scripts/release_gate.py`, tables in `eval/oracle/release.toml`) then says "not measured" and never passes it. `--out`
defaults to `~/diffctx-evidence/evidence/<sha>/`. A blind round is read through its counters artifacts only: rows are
never downloaded. Of the artifacts of one name a re-run leaves, the newest is read, and one older than the start of the
run's last attempt is left out with a message.

Every file names what it read under `reads`: the policy (`release.toml`, `gates.toml`) by sha256, the binary (`--binary`) by
sha256 and `provenance.engine.build`, each artifact by id, digest, run and attempt, each log by sha256.

`github` is the only thing that touches the network (the `gh` CLI); every writer is a function of what it returns.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import re
import subprocess
import sys
import tempfile
import time
import tomllib
import zipfile
from collections import Counter
from datetime import datetime
from pathlib import Path
from typing import Any

DEFAULT_REPO = "nikolay-e/diffctx"
PROTECTED_BRANCH = "main"
ROOT = Path(__file__).resolve().parents[1]
POLICY_FILES = ("release.toml", "gates.toml")
ORACLE_WORKFLOW = ("oracle", ".github/workflows/oracle.yml")
REQUIRED_ORACLE_JOBS = ("Plan", "Build diffctx", "Report and gate")
FULL_SHA = re.compile(r"[0-9a-f]{40}")
ATTEMPTS = 3
RUN_LIMIT = 5000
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
IDENTITY_ARTIFACT = "identity-report"
ACCOUNT_RECORDED = ("use", "declaration", "not_ours", "gap")
REPORT_ARTIFACT = re.compile(r"oracle-(?:report|blind)-.+")


def unpack_zip(data: bytes, dest: Path) -> None:
    """Unpack an artifact into a new, empty directory; a member that would land outside it refuses the whole archive."""
    dest.mkdir(parents=True, exist_ok=False)
    root = dest.resolve()
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        for member in archive.infolist():
            if not (root / member.filename).resolve().is_relative_to(root):
                raise SystemExit(f"artifact member {member.filename!r} escapes its directory: refused")
        archive.extractall(root)


class Github:
    """The few Actions calls the writers make, through the `gh` CLI the owner is signed in with."""

    def __init__(self, repo: str = DEFAULT_REPO) -> None:
        self.repo = repo
        self.read: list[dict[str, Any]] = []  # every artifact taken: id, name, digest, run, attempt

    def _gh(self, *args: str, binary: bool = False) -> Any:
        """One call, tried three times: a log stream is cancelled by GitHub now and then."""
        for attempt in range(ATTEMPTS):
            done = subprocess.run(["gh", *args], capture_output=True, text=not binary, check=False)
            if not done.returncode:
                return done.stdout
            time.sleep(attempt * 3)
        raise SystemExit(f"gh {' '.join(args[:3])} failed: {str(done.stderr).strip()[:300]}")

    def run(self, run_id: int) -> dict[str, Any]:
        fields = "jobs,headSha,workflowName,status,conclusion,createdAt,startedAt,attempt,event,headBranch"
        run = json.loads(self._gh("run", "view", str(run_id), "-R", self.repo, "--json", fields))
        path = self._gh("api", f"repos/{self.repo}/actions/runs/{run_id}", "--jq", ".path").strip()
        return {**run, "path": path}

    def job_log(self, job_id: int) -> str:
        return self._gh("run", "view", "--job", str(job_id), "-R", self.repo, "--log")

    def artifacts(self, run_id: int) -> list[dict[str, Any]]:
        """Every artifact of the run, a re-run's included: `id`, `name`, `created_at`, `digest`."""
        jq = ".artifacts[] | {id, name, created_at, digest}"
        out = self._gh("api", f"repos/{self.repo}/actions/runs/{run_id}/artifacts", "--paginate", "--jq", jq)
        return [json.loads(line) for line in out.splitlines() if line.strip()]

    def download_artifact(self, artifact_id: int, dest: Path) -> str:
        """Unpack the artifact into `dest`; the sha256 of the archive that was downloaded."""
        data = self._gh("api", f"repos/{self.repo}/actions/artifacts/{artifact_id}/zip", binary=True)
        unpack_zip(data, dest)
        return hashlib.sha256(data).hexdigest()

    def file_at(self, sha: str, path: str) -> str | None:
        """The file as the commit holds it; None when it is not there or cannot be read."""
        done = subprocess.run(
            ["gh", "api", f"repos/{self.repo}/contents/{path}?ref={sha}", "-H", "Accept: application/vnd.github.raw"],
            capture_output=True,
            text=True,
            check=False,
        )
        return None if done.returncode else done.stdout

    def has_file(self, sha: str, path: str) -> bool | None:
        """True or False when GitHub answers for the commit; None when it does not (a missing commit, no network)."""
        done = subprocess.run(
            ["gh", "api", f"repos/{self.repo}/contents/{path}?ref={sha}", "--jq", ".type"],
            capture_output=True,
            text=True,
            check=False,
        )
        if not done.returncode:
            return True
        return False if "404" in done.stderr and "No commit found" not in done.stderr else None

    def required_checks(self) -> list[str] | None:
        """The status checks the protected branch requires; None when GitHub does not answer (no network, no admin right)."""
        endpoint = f"repos/{self.repo}/branches/{PROTECTED_BRANCH}/protection/required_status_checks"
        done = subprocess.run(
            ["gh", "api", endpoint, "--jq", "[.checks[].context, .contexts[]] | unique"],
            capture_output=True,
            text=True,
            check=False,
        )
        return None if done.returncode else json.loads(done.stdout)

    def runs(self, workflow: str) -> list[dict[str, Any]]:
        fields = "databaseId,conclusion,createdAt,headBranch,headSha,event,status"
        return json.loads(self._gh("run", "list", "-R", self.repo, "-w", workflow, "-L", str(RUN_LIMIT), "--json", fields))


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


def succeeded(jobs: list[dict[str, Any]], name: str) -> bool:
    """A job of that name ran and every one of them succeeded: a missing job and a skipped one pass nothing."""
    named = [job for job in jobs if job["name"] == name]
    return bool(named) and all(map(passed, named))


def ci(run: dict[str, Any], github: Github) -> dict[str, Any]:
    """Every job of the run, and the checks the protected branch requires: each must be there and have succeeded.

    A skipped job passes nothing, so a required check that was skipped (a push run skips what a pull request run
    runs) is `required_unpassed`. Unreadable protection leaves the two required fields out: not measured, never 0.
    """
    jobs = run["jobs"]
    evidence: dict[str, Any] = {
        "workflow": run["workflowName"],
        "event": run.get("event"),
        "jobs": len(jobs),
        "failed": sum(job["conclusion"] in FAILED for job in jobs),
        "unfinished": sum(job["status"] != "completed" for job in jobs),
        "skipped": sum(job["conclusion"] == "skipped" for job in jobs),
        "skipped_names": sorted(job["name"] for job in jobs if job["conclusion"] == "skipped"),
    }
    required = github.required_checks()
    if required is not None:
        evidence["required"] = required
        evidence["required_unpassed"] = [name for name in required if not succeeded(jobs, name)]
    return {key: value for key, value in evidence.items() if value is not None}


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
    remainder = account_remainder(github, run)
    if remainder is not None:
        evidence["remainder"] = remainder
    return evidence


def account_remainder(github: Github, run: dict[str, Any]) -> int | None:
    """The matches no use, declaration, not-ours or gap records, summed over the `account` lines of the run's identity report.

    No artifact, no account line or a line that does not parse or lacks a count is no reading: None, never 0.
    """
    with tempfile.TemporaryDirectory(prefix="identity-") as scratch:
        if not artifact_dir(github, run, IDENTITY_ARTIFACT, Path(scratch)):
            return None
        remainder, accounts = 0, 0
        for path in sorted(Path(scratch).rglob("*.jsonl")):
            for line in path.read_text("utf-8").splitlines():
                try:
                    row = json.loads(line)
                    if row["identity"] == "account":
                        remainder += row["matches"] - sum(row[key] for key in ACCOUNT_RECORDED)
                        accounts += 1
                except (ValueError, KeyError, TypeError):
                    return None
    return remainder if accounts else None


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


def moment(stamp: str) -> datetime:
    return datetime.fromisoformat(stamp.replace("Z", "+00:00"))


def artifact_dir(github: Github, run: dict[str, Any], pattern: str, scratch: Path) -> list[str]:
    """Download the newest artifact of each name matching `pattern` into `scratch/<name>`; the names read.

    A re-run leaves two artifacts of one name that `gh run download --name` refuses to take, so they are listed and one is
    taken by id. One made before the run's last attempt began is that attempt's predecessor's, not its reading.
    """
    newest: dict[str, dict[str, Any]] = {}
    for artifact in github.artifacts(run["databaseId"]):
        name = artifact["name"]
        if re.fullmatch(pattern, name) and (
            name not in newest or (artifact["created_at"], artifact["id"]) > (newest[name]["created_at"], newest[name]["id"])
        ):
            newest[name] = artifact
    started = run.get("startedAt")
    read = []
    for name, artifact in sorted(newest.items()):
        if started and moment(artifact["created_at"]) < moment(started):
            print(
                f"run {run['databaseId']}: artifact {name} (id {artifact['id']}) is from {artifact['created_at']}, before the last attempt began at {started}: left out",
                file=sys.stderr,
            )
            continue
        digest = github.download_artifact(artifact["id"], scratch / name)
        if artifact.get("digest") not in (None, f"sha256:{digest}"):
            raise SystemExit(f"artifact {name} (id {artifact['id']}): downloaded {digest}, GitHub lists {artifact['digest']}")
        github.read.append(
            {
                "id": artifact["id"],
                "name": name,
                "digest": f"sha256:{digest}",
                "run": run["databaseId"],
                "attempt": run.get("attempt"),
            }
        )
        read.append(name)
    return read


def mutations(run: dict[str, Any], github: Github) -> dict[str, Any]:
    job = first_job(run, "verdict")
    if job is None:
        return {}
    evidence: dict[str, Any] = {"rc": 0 if passed(job) else 1}
    with tempfile.TemporaryDirectory(prefix="mutants-") as scratch:
        if not artifact_dir(github, run, "verdict", Path(scratch)):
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
    """The corpus, blindness and index-only mark of an oracle run, from the Plan job's env block; empty when it names none."""
    job = first_job(run, "Plan")
    if job is None:
        return {}
    lines = texts(github.job_log(job["databaseId"]))
    named = next((m for line in lines if (m := CORPUS_ENV.search(line))), None)
    if named is None:
        return {}
    corpus = named[1]
    index_only = next((m[1] for line in lines if (m := INDEX_ONLY_ENV.search(line))), "") == "true"
    labels = next((json.loads(m[1]) for line in lines if (m := LABELS_ENV.search(line))), [])
    for label in labels:
        if label == "oracle:index-seeds":
            index_only = True
        if m := re.fullmatch(r"oracle:(seed-\d+)", label):
            corpus = f"seeds/{m[1]}.toml"
    return {"set": Path(corpus or "corpus.toml").stem, "index_only": index_only}


def set_file(name: str) -> str:
    return "eval/oracle/corpus.toml" if name == "corpus" else f"eval/oracle/seeds/{name}.toml"


def earlier_use(github: Github, earlier: dict[str, Any], name: str) -> bool | None:
    """Did an earlier oracle run spend the set `name`: it measured it, and left a report or blind artifact, whatever it concluded.

    A run whose Plan inputs cannot be read but which left an artifact used the set unless the set's file was not yet in its
    commit; None when that cannot be read either.
    """
    if not any(REPORT_ARTIFACT.fullmatch(artifact["name"]) for artifact in github.artifacts(earlier["databaseId"])):
        return False
    try:
        inputs = oracle_inputs(github, github.run(earlier["databaseId"]))
    except SystemExit:
        inputs = {}
    if inputs:
        return inputs["set"] == name and not inputs["index_only"]
    return github.has_file(earlier["headSha"], set_file(name))


def first_run(github: Github, run: dict[str, Any], run_id: int, name: str) -> bool | None:
    """No earlier oracle run, on any ref, used the set. None when a run's use cannot be told or the list reached its limit.

    Another attempt of the same run is the same run id, so it is the same use.
    """
    earlier_runs = github.runs("oracle.yml")
    unknown = len(earlier_runs) >= RUN_LIMIT
    for earlier in earlier_runs:
        if earlier["databaseId"] == run_id or earlier["createdAt"] >= run["createdAt"]:
            continue
        used = earlier_use(github, earlier, name)
        if used:
            return False
        unknown = unknown or used is None
    return None if unknown else True


def held_out(github: Github, sha: str, name: str) -> bool | None:
    """Whether `seeds/draw.toml` at the run's commit lists the set with `holdout = true`; the corpus is never one."""
    if name == "corpus":
        return False
    text = github.file_at(sha, "eval/oracle/seeds/draw.toml")
    try:
        sets = tomllib.loads(text or "")["set"]
    except (KeyError, tomllib.TOMLDecodeError):
        return None
    number = re.fullmatch(r"seed-(\d+)", name)
    return any(number and row.get("number") == int(number[1]) and row.get("holdout") is True for row in sets)


def report_payload(budget_dir: Path, label: str) -> dict[str, Any] | None:
    """`<budget>/report.json` of a measured round, or the counters-only verdict of a blind one."""
    full = next((path for path in budget_dir.rglob("report.json") if path.parent.name == label), None)
    if full is not None:
        return json.loads(full.read_text("utf-8"))
    blind = next(budget_dir.rglob("blind.json"), None)
    counters = json.loads(blind.read_text("utf-8")).get("budgets", {}).get(label) if blind else None
    return {**counters, "blind": True} if counters else None


def release_policy() -> dict[str, Any]:
    return tomllib.loads((ROOT / "eval" / "oracle" / "release.toml").read_text("utf-8"))


def policy_reads() -> dict[str, str]:
    """sha256 of each policy file the judge reads, as this checkout holds it."""
    return {name: hashlib.sha256((ROOT / "eval" / "oracle" / name).read_bytes()).hexdigest() for name in POLICY_FILES}


def check_round(run: dict[str, Any], run_id: int, sha: str | None, ref: str | None) -> list[str]:
    """Refuse a run that is not a finished run of the oracle workflow on the commit and branch asked for.

    The jobs it returns as problems leave the run incomplete: its reports are not read, and no other run of the same commit
    lends what it lacks. Jobs of an earlier attempt that a re-run kept count as they concluded.
    """
    name, path = ORACLE_WORKFLOW
    if run.get("workflowName") != name or str(run.get("path", "")).partition("@")[0] != path:
        raise SystemExit(f"run {run_id} is a run of {run.get('workflowName')!r} ({run.get('path')!r}), not of {path}")
    if run["status"] != "completed":
        raise SystemExit(f"run {run_id} is {run['status']}: it has no reading yet")
    if not FULL_SHA.fullmatch(run["headSha"]) or (sha and run["headSha"] != sha):
        raise SystemExit(f"run {run_id} was made on {run['headSha']}, not on {sha}")
    if ref and run["headBranch"] != ref:
        raise SystemExit(f"run {run_id} was made on branch {run['headBranch']}, not on {ref}")
    jobs = {job["name"]: job["conclusion"] for job in run["jobs"]}
    problems = [f"required job {required!r} is missing" for required in REQUIRED_ORACLE_JOBS if required not in jobs]
    problems += [
        f"job {job!r} concluded {conclusion}" for job, conclusion in jobs.items() if conclusion not in ("success", "skipped")
    ]
    problems += [
        f"job {job!r} was skipped" for job, conclusion in jobs.items() if conclusion == "skipped" and job.startswith("Measure ")
    ]
    if not any(job.startswith("Measure ") for job in jobs):
        problems.append("no Measure job")
    for problem in problems:
        print(f"run {run_id}: incomplete: {problem}", file=sys.stderr)
    return problems


def oracle_files(github: Github, run: dict[str, Any], prefix: str, budgets: list[str]) -> tuple[dict[str, Any], str | None]:
    """The reports of every budget of the gate, from the run's own `oracle-report-full` artifact, and the scope its name states.

    One budget missing leaves the run incomplete: nothing is read, because the other run of the commit that has it is
    another measurement.
    """
    files: dict[str, Any] = {}
    with tempfile.TemporaryDirectory(prefix="oracle-") as scratch:
        names = artifact_dir(github, run, r"oracle-report-full", Path(scratch))
        for label in budgets if names else ():
            payload = report_payload(Path(scratch), label)
            if payload is not None:
                files[f"{prefix}-{label}/report.json"] = payload
                files[f"{prefix}-{label}/sha"] = run["headSha"] + "\n"
    if not names:
        print(f"run {run['databaseId']}: no oracle-report-full artifact of its last attempt: no report read", file=sys.stderr)
        return {}, None
    if len(files) != 2 * len(budgets):
        print(f"run {run['databaseId']}: not every budget of {budgets} is in its report: no report read", file=sys.stderr)
        return {}, None
    return files, "full"


def round_fields(run: dict[str, Any], run_id: int, inputs: dict[str, Any], scope: str | None) -> dict[str, Any]:
    """What every reading of an oracle run says of itself; a field the run does not show is left out."""
    fields = {
        "run": run_id,
        "attempt": run.get("attempt"),
        "scope": scope,
        "set": inputs.get("set"),
        "workflow": run["path"].partition("@")[0],
        "ref": run["headBranch"],
        "event": run.get("event"),
    }
    return {key: value for key, value in fields.items() if value is not None}


def oracle(run: dict[str, Any], github: Github, run_id: int, sha: str | None = None, ref: str | None = None) -> dict[str, Any]:
    problems = check_round(run, run_id, sha, ref)
    inputs = oracle_inputs(github, run)
    if inputs.get("index_only"):
        raise SystemExit(f"run {run_id} only built indexes: it measured nothing")
    files, scope = ({}, None) if problems else oracle_files(github, run, "oracle", release_policy()["scip_oracle"]["budgets"])
    if any(isinstance(value, dict) and value.get("blind") for value in files.values()):
        raise SystemExit(f"run {run_id} is a blind round: its reading is the holdout gate's")
    return {**files, "oracle.json": round_fields(run, run_id, inputs, scope)} if files else files


def holdout(run: dict[str, Any], github: Github, run_id: int, sha: str | None = None, ref: str | None = None) -> dict[str, Any]:
    """`holdout.json` always, from what the run shows of itself; the reports only of a complete run. Its `set` is a `seed-N`."""
    problems = check_round(run, run_id, sha, ref)
    inputs = oracle_inputs(github, run)
    if inputs.get("index_only"):
        raise SystemExit(f"run {run_id} only built indexes: it measured nothing")
    if not re.fullmatch(r"seed-\d+", inputs.get("set", "")):
        raise SystemExit(f"run {run_id} measured {inputs.get('set')!r}, not a seed set: it is no holdout round")
    files, scope = ({}, None) if problems else oracle_files(github, run, "holdout", release_policy()["holdout"]["budgets"])
    fields = round_fields(run, run_id, inputs, scope)
    fields["first_run"] = first_run(github, run, run_id, inputs["set"])
    fields["held_out"] = held_out(github, run["headSha"], inputs["set"])
    return {**files, "holdout.json": {key: value for key, value in fields.items() if value is not None}}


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
    """The cells that enter: no false absence among at least `[precise.cells] n_min` of release.toml. `recall` is left out where
    no truth site was seen."""
    policy = release_policy()["precise"]["cells"]
    n_min, numerator = policy["n_min"], policy["upper_bound_numerator"]
    entered = []
    for (language, relation), total in sorted(tally.items()):
        n = total["absences"]
        if total["false"] or n < n_min:
            continue
        cell: dict[str, Any] = {
            "language": language,
            "relation": relation,
            "n": n,
            "false": 0,
            "upper_bound": numerator / n,
            "data": data,
        }
        if total["truth"]:
            cell["recall"] = round(total["tp"] / total["truth"], 3)
        entered.append(cell)
    return entered


VOCABULARY = "crates/diffctx-resolve/src/vocabulary.rs"
TIERS_BLOCK = re.compile(r"const TIERS:[^=]*=\s*&\[(.*?)\n\];", re.DOTALL)
TIERS_ROW = re.compile(r'\(\s*Tier::(One|Two),\s*"([^"]+)",\s*&\[([^\]]*)\]', re.DOTALL)
PRECISE_BLOCK = re.compile(r"const PRECISE:[^=]*=\s*&\[(.*?)\];", re.DOTALL)
PRECISE_ROW = re.compile(r'\(\s*"([^"]+)",\s*RelationKind::(\w+)\s*\)')
README_TIER_ROW = re.compile(r"^\|\s*([12])\s*\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|\s*$")
CONDITIONAL_PRECISE = re.compile(r"until (?:a|that|its|the) cell is precise", re.IGNORECASE)
UNCONDITIONAL_MD = re.compile(r"\bno (?:static )?callers? found\b|\b0 caller\(s\)|\bnothing calls them\b")
MODEL_QUALIFIER = "(heuristic model)"

# The one changed function nobody calls, per Tier 1 and Tier 2 language (its first name in `TIERS`): `@` is 1, then 2.
SNIPPETS = {
    "python": ("app/users.py", "def orphan(i):\n    return i + @\n"),
    "typescript": ("src/users.ts", "export function orphan(i: number): number {\n  return i + @;\n}\n"),
    "rust": ("src/lib.rs", "pub fn orphan(i: i32) -> i32 {\n    i + @\n}\n"),
    "kotlin": ("src/Users.kt", "fun orphan(i: Int): Int {\n    return i + @\n}\n"),
    "go": ("svc/users.go", "package svc\n\nfunc Orphan(id int) int {\n\treturn id + @\n}\n"),
    "java": ("src/Users.java", "public class Users {\n    int orphan(int i) {\n        return i + @;\n    }\n}\n"),
    "php": ("src/users.php", "<?php\nfunction orphan($i) {\n    return $i + @;\n}\n"),
    "c": ("src/users.c", "int orphan(int i) {\n    return i + @;\n}\n"),
    "cpp": ("src/users.cpp", "int orphan(int i) {\n    return i + @;\n}\n"),
    "swift": ("Sources/Users.swift", "func orphan(_ i: Int) -> Int {\n    return i + @\n}\n"),
    "sql": ("db/users.sql", "CREATE FUNCTION orphan(i integer) RETURNS integer AS $$ SELECT i + @; $$ LANGUAGE sql;\n"),
    "bash": ("bin/users.sh", "orphan() {\n  echo $(($1 + @))\n}\n"),
    "yaml": ("deploy/users.yaml", 'kind: ConfigMap\nmetadata:\n  name: orphan\ndata:\n  retries: "@"\n'),
    "terraform": ("infra/main.tf", 'variable "orphan" {\n  type    = number\n  default = @\n}\n'),
    "dockerfile": ("Dockerfile", "FROM alpine\nARG ORPHAN=@\nRUN echo $ORPHAN\n"),
    "html": ("web/index.html", '<div id="orphan">@</div>\n'),
}


def read_at(sha: str, git_dir: Path, path: str) -> str | None:
    done = subprocess.run(["git", "-C", str(git_dir), "show", f"{sha}:{path}"], capture_output=True, text=True, check=False)
    return None if done.returncode else done.stdout


def vocabulary_tiers(text: str) -> list[tuple[int, str, list[str]]]:
    """(tier, README name, language names) per row of `TIERS`."""
    block = TIERS_BLOCK.search(text)
    return [
        ({"One": 1, "Two": 2}[m[1]], m[2], re.findall(r'"([^"]+)"', m[3])) for m in TIERS_ROW.finditer(block[1] if block else "")
    ]


def vocabulary_precise(text: str) -> set[tuple[str, str]]:
    """The (language, relation) pairs `PRECISE` declares: `RelationKind::TypeUse` is `type_use`."""
    block = PRECISE_BLOCK.search(text)
    return {(m[1], re.sub(r"(?<!^)(?=[A-Z])", "_", m[2]).lower()) for m in PRECISE_ROW.finditer(block[1] if block else "")}


def readme_mismatch(readme: str, vocabulary: str) -> int:
    """Languages whose tier the README table states otherwise than `TIERS`, README rows that call a cell precise while
    `PRECISE` declares none for their languages, and `PRECISE` cells of a language no tier names."""
    in_vocabulary = {name: (tier, names) for tier, name, names in vocabulary_tiers(vocabulary)}
    declared = {language for language, _ in vocabulary_precise(vocabulary)}
    in_readme: dict[str, tuple[int, str]] = {}
    for line in readme.splitlines():
        if m := README_TIER_ROW.match(line):
            for name in m[2].split(", "):
                in_readme[name.strip()] = (int(m[1]), m[3])
    mismatches = sum(
        in_readme.get(name, (None,))[0] != in_vocabulary.get(name, (None,))[0] for name in in_readme.keys() | in_vocabulary.keys()
    )
    for name, (_, promise) in in_readme.items():
        claims_precise = re.search(r"\bprecise\b", CONDITIONAL_PRECISE.sub("", promise), re.IGNORECASE)
        mismatches += bool(claims_precise) and declared.isdisjoint(in_vocabulary.get(name, (0, []))[1])
    modelled = {language for _, names in in_vocabulary.values() for language in names}
    return mismatches + len(declared - modelled)


def make_repo(root: Path, path: str, source: str) -> None:
    """A git repository of two commits: the file, then the same function changed."""
    git = ["git", "-c", "user.name=probe", "-c", "user.email=probe@example.invalid", "-c", "commit.gpgsign=false"]
    environment = {
        "PATH": "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_CONFIG_SYSTEM": "/dev/null",
    }
    subprocess.run(["git", "init", "-q", "-b", "main", str(root)], check=True, capture_output=True, env=environment)
    for variant in ("1", "2"):
        target = root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(source.replace("@", variant), encoding="utf-8")
        subprocess.run([*git, "-C", str(root), "add", "."], check=True, capture_output=True, env=environment)
        subprocess.run([*git, "-C", str(root), "commit", "-q", "-m", variant], check=True, capture_output=True, env=environment)


def asks(binary: Path, root: Path, fmt: str) -> str | None:
    done = subprocess.run(
        [str(binary), "--diff", "HEAD~1..HEAD", "--mode", "impact", "-q", "-f", fmt],
        cwd=root,
        capture_output=True,
        text=True,
        check=False,
    )
    return None if done.returncode else done.stdout


def unconditional_in_md(answer: str) -> int:
    return sum(bool(UNCONDITIONAL_MD.search(line)) and MODEL_QUALIFIER not in line for line in answer.splitlines())


def unconditional_in_json(answer: dict[str, Any], declared: bool) -> int:
    summary = answer.get("summary", {})
    return int(summary.get("callers", {}).get("n") == 0 and summary.get("bound") != ("precise" if declared else "model"))


def phrasing(binary: Path, sha: str, vocabulary: str, scratch: Path) -> tuple[dict[str, int], str | None]:
    """`phrasing_checks` and `unconditional_absences` over one tiny repository per Tier 1 and Tier 2 language, in md and json.

    Empty counts when the binary was not built from `sha` or an answer is missing: a count over fewer answers than were
    asked for would claim a reading it did not make. The second value is the build the binary's own answers state.
    """
    declared = {language for language, _ in vocabulary_precise(vocabulary)}
    checks = absences = 0
    build = None
    for _, _, names in vocabulary_tiers(vocabulary):
        if names[0] not in SNIPPETS:
            print(f"phrasing: no snippet for {names[0]}: the checks are left out", file=sys.stderr)
            return {}, build
        root = scratch / names[0]
        make_repo(root, *SNIPPETS[names[0]])
        md, raw = asks(binary, root, "md"), asks(binary, root, "json")
        if md is None or raw is None:
            print(f"phrasing: the binary failed on the {names[0]} repository: the checks are left out", file=sys.stderr)
            return {}, build
        answer = json.loads(raw)
        build = answer.get("provenance", {}).get("engine", {}).get("build")
        if build != sha:
            print(f"phrasing: the binary was built from {build}, not {sha}: the checks are left out", file=sys.stderr)
            return {}, build
        checks += 2
        absences += unconditional_in_md(md) + unconditional_in_json(answer, not declared.isdisjoint(names))
    return {"phrasing_checks": checks, "unconditional_absences": absences}, build


def tier_reading(sha: str, git_dir: Path, binary: Path | None) -> tuple[dict[str, Any], dict[str, Any]]:
    """The README and `vocabulary.rs` as `sha` holds them, and with `binary` the answers its phrasing gives; then what was read:
    the binary's sha256 and the build its answers state."""
    reads: dict[str, Any] = {}
    reading: dict[str, Any] = {}
    readme, vocabulary = read_at(sha, git_dir, "README.md"), read_at(sha, git_dir, VOCABULARY)
    if binary is not None:
        reads["binary"] = {"sha256": hashlib.sha256(binary.read_bytes()).hexdigest()}
    if readme is None or vocabulary is None:
        print(f"the README or {VOCABULARY} cannot be read at {sha} in {git_dir}: left out", file=sys.stderr)
        return reading, reads
    reading = {"tier_table_sha": sha, "readme_mismatch": readme_mismatch(readme, vocabulary)}
    if binary is not None:
        with tempfile.TemporaryDirectory(prefix="phrasing-") as scratch:
            counts, build = phrasing(binary, sha, vocabulary, Path(scratch))
        reading |= counts
        if build is not None:
            reads["binary"]["build"] = build
    return reading, reads


def precise(
    run: dict[str, Any] | None,
    github: Github,
    run_id: int | None,
    also: tuple[int, ...] = (),
    reading: dict[str, Any] | None = None,
    sha: str | None = None,
    ref: str | None = None,
) -> dict[str, Any]:
    """`precise.json`: the tier table reading, and from the `oracle-blind-*` counters of one or more rounds of one commit
    (seed-7 and seed-8 together) the cells.

    `cells` holds only the cells that enter PRECISE (`precise_cells`), which the gate then judges for recall, controls and
    the blind sets named in `data`; `shadow` lists every cell with its `n` and `false`, entered or not. `controls` stays
    unwritten: no counter knows the controls, so the gate reports them as not measured. Without a round, `run`, `data` and
    `shadow` are left out and `cells` is empty.
    """
    payload: dict[str, Any] = {**(reading or {}), "cells": []}
    if run is None or run_id is None:
        return {"precise.json": payload}
    runs = [run, *(github.run(other) | {"databaseId": other} for other in also)]
    if len({r["headSha"] for r in runs}) > 1:
        raise SystemExit("the runs were built from more than one commit: their counters cannot be joined")
    for each in runs:
        if check_round(each, each["databaseId"], sha or (reading or {}).get("tier_table_sha"), ref):
            raise SystemExit(f"run {each['databaseId']} is incomplete: its counters are not read")
    sets: list[str] = []
    files: list[Path] = []
    payload["run"] = run_id
    if also:
        payload["runs"] = [r["databaseId"] for r in runs]
    with tempfile.TemporaryDirectory(prefix="blind-") as scratch:
        for index, each in enumerate(runs):
            inputs = oracle_inputs(github, each)
            sets += [inputs["set"]] if inputs else []
            if artifact_dir(github, each, r"oracle-blind-.*", Path(scratch) / str(index)):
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
    line, an older build) is no review. Copies of the log overlap (`.log.1`, daily copies), so a line is read once.
    """
    fires, seen = [], set()
    for path in paths:
        for line in path.read_text("utf-8", errors="replace").splitlines():
            fields = line.split()
            if len(fields) < HOOK_LINE_MIN_FIELDS or not fields[0].isdigit() or not fields[6].endswith("ms"):
                continue
            if fields[-1] != version or line in seen:
                continue
            seen.add(line)
            flags = dict(f.split("=", 1) for f in fields[8:-1] if "=" in f)
            fires.append(
                {
                    "ts": int(fields[0]),
                    "outcome": fields[5],
                    "repo": fields[7],
                    "call": flags.get("call", "-"),
                    "review": flags.get("review") == "1",
                    "deadline": flags.get("stop") == "deadline",
                    "limit": flags.get("stop") == "limit",
                }
            )
    return fires


def once_per_call(fires: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Two registrations of the hook log one call twice: it is one review, stopped if either line says so."""
    calls: dict[str | int, dict[str, Any]] = {}
    for index, fire in enumerate(fires):
        first = calls.setdefault(fire["call"] if fire["call"] != "-" else index, dict(fire))
        for stop in ("deadline", "limit"):
            first[stop] |= fire[stop]
    return list(calls.values())


def looks(reviews: list[dict[str, Any]], marks: list[list[int]]) -> list[str]:
    ordered = sorted(reviews, key=lambda f: f["ts"])
    reached = []
    for at, mark in marks:
        stops = sum(f["deadline"] for f in ordered[:at])
        if stops >= mark:
            reached.append(f"{stops} deadline stops in the first {min(at, len(ordered))} reviews (mark: {mark} at {at})")
    return reached


def soak(fires: list[dict[str, Any]], home: Path) -> dict[str, Any]:
    """Reviews are the fires that analysed a change (or tried to): the denominator the owner asked for.

    The hook flags each review and the reason it stopped early; a review that stopped at `deadline` counts as partial at
    the deadline, one that stopped at `limit` as partial at the limit. `window` runs from the first to the last fire of the
    version, which is what the MCP client's logs are read over. A working day is a Monday to Friday date with a review
    that `[soak] uncounted_days` does not name; an `error:*` outcome of any fire is a delivery break. The stops by group
    and `looks` are for a reader, no gate judges them.
    """
    policy = release_policy()["soak"]
    reviews = once_per_call([f for f in fires if f["review"]])
    partial = [f for f in reviews if f["deadline"]]
    limited = [f for f in reviews if f["limit"]]
    days = {datetime.fromtimestamp(f["ts"]).date() for f in reviews}

    def under(repo: str, root: str) -> bool:
        return repo == root or repo.startswith(root + "/")

    def in_worktree(repo: str) -> bool:
        return under(repo, f"{home}/.worktrees") or "/.claude/worktrees/" in repo

    apps = Counter(
        in_worktree(f["repo"]) for f in reviews if under(f["repo"], f"{home}/apps") or under(f["repo"], f"{home}/.worktrees/apps")
    )
    per_repo: dict[str, Counter] = {}
    per_checkout: dict[str, Counter[str]] = {}
    for f in reviews:
        if f["repo"] == "-":
            continue
        checkout = per_checkout.setdefault("worktree" if in_worktree(f["repo"]) else "main", Counter())
        for group in (checkout, per_repo.setdefault(f["repo"], Counter())):
            group["reviews"] += 1
            group["partial_deadline"] += f["deadline"]
            group["partial_limit"] += f["limit"]

    return {
        "fires": len(fires),
        **({"window": {"from": min(f["ts"] for f in fires), "to": max(f["ts"] for f in fires)}} if fires else {}),
        "reviews": len(reviews),
        "apps_reviews": apps[False],
        "apps_worktree_reviews": apps[True],
        "working_days": sum(day.weekday() < 5 and day.strftime("%m-%d") not in policy["uncounted_days"] for day in days),
        "days_with_reviews": len(days),
        "partial_deadline": len(partial),
        "partial_limit": len(limited),
        **({"partial_deadline_share": len(partial) / len(reviews)} if reviews else {}),
        "delivery_breaks": sum(f["outcome"].startswith(ERROR_PREFIX) for f in fires),
        "outcomes": dict(Counter(f["outcome"] for f in fires).most_common()),
        "per_repo": [
            {"repo": repo, **dict(count)} for repo, count in sorted(per_repo.items(), key=lambda kv: (-kv[1]["reviews"], kv[0]))
        ],
        "per_checkout": {checkout: dict(count) for checkout, count in sorted(per_checkout.items())},
        "looks": looks(reviews, policy["look_at_deadline_stops"]),
    }


MCP_CONNECTED = "Connection established with capabilities: "
MCP_CALL = re.compile(r"^Calling MCP tool: (\S+)")
MCP_DONE = re.compile(r"^Tool '(.+)' completed successfully in ")
MCP_FAILED = re.compile(r"^Tool '(.+)' failed after ")
MCP_CONNECTION_FAILED = re.compile(r"^Connection (?:failed|error|timeout|abandoned)", re.IGNORECASE)
MCP_CONNECTION_ENDED = re.compile(
    r"^Starting connection|SIGINT to MCP server|MCP server process exited|connection closed after|connection dropped after|^Cleared connection cache"
)


def mcp_files(places: list[Path]) -> list[Path]:
    return sorted({file for place in places for file in ([place] if place.is_file() else place.rglob("*.jsonl"))})


def mcp_events(path: Path) -> list[tuple[float, str, str]]:
    """(epoch seconds, session, message) per line of an MCP client log that has a timestamp and a message."""
    events = []
    for line in path.read_text("utf-8", errors="replace").splitlines():
        try:
            row = json.loads(line)
            message = row.get("debug") or row.get("error")
            if isinstance(message, str) and isinstance(row.get("timestamp"), str):
                events.append((moment(row["timestamp"]).timestamp(), str(row.get("sessionId") or path.name), message))
        except (ValueError, AttributeError):
            continue
    return events


class McpTally:
    """Calls, failures and sessions of the diffctx connections of exactly one version, inside a window.

    A connection is of the version its own `Connection established` line states; a call or failure before such a line is of
    no version and is not counted. A call is closed by `completed successfully` (a success) or `failed after` (a failure);
    one still open when its connection ends, or when a call opened after it completed, is a failure; the open calls of a
    log that ends with the connection live are neither. A connection or startup error after the line of that version is a
    failure.
    """

    def __init__(self, version: str, window: dict[str, int]) -> None:
        self.version, self.window = version, window
        self.calls = self.failures = 0
        self.sessions: set[str] = set()
        self.skipped: Counter = Counter()
        self.used: set[Path] = set()

    def within(self, at: float) -> bool:
        return self.window["from"] <= at <= self.window["to"]

    def close(self, call: tuple[str, float, str], failed: bool) -> None:
        if not self.within(call[1]):
            self.skipped["call outside the window"] += 1
            return
        self.calls += 1
        self.failures += failed
        self.sessions.add(call[2])

    def finish(self, opened: list[tuple[str, float, str]], upto: int, failed: bool) -> None:
        """Close the call at `upto` with its outcome and every call opened before it as failed."""
        for earlier in opened[:upto]:
            self.close(earlier, True)
        self.close(opened[upto], failed)
        del opened[: upto + 1]

    def scan(self, path: Path) -> None:
        ours = had_line = False
        opened: list[tuple[str, float, str]] = []
        for at, session, message in mcp_events(path):
            if message.startswith(MCP_CONNECTED):
                self.finish_all(opened)
                try:
                    server = json.loads(message[len(MCP_CONNECTED) :]).get("serverVersion", {})
                except ValueError:
                    server = {}
                ours, had_line = server.get("name") == "diffctx" and server.get("version") == self.version, True
                if ours:
                    self.used.add(path)
                else:
                    self.skipped["connection of another server or version"] += 1
            elif MCP_CONNECTION_ENDED.search(message):
                self.finish_all(opened)
                ours = False
                had_line = had_line and not message.startswith("Starting connection")
            elif MCP_CONNECTION_FAILED.search(message):
                if ours and self.within(at):
                    self.failures += 1
                elif not ours and not had_line:
                    self.skipped["connection failure before any version line"] += 1
            elif ours and (call := MCP_CALL.match(message)):
                opened.append((call[1], at, session))
            elif ours and (done := MCP_DONE.match(message) or MCP_FAILED.match(message)):
                position = next((i for i, (tool, _, _) in enumerate(opened) if tool == done[1]), None)
                if position is not None:
                    self.finish(opened, position, MCP_FAILED.match(message) is not None)
        self.skipped["call open at the end of a live log"] += len(opened)

    def finish_all(self, opened: list[tuple[str, float, str]]) -> None:
        for call in opened:
            self.close(call, True)
        opened.clear()

    def counts(self) -> dict[str, int]:
        if not self.calls:
            return {}
        return {"mcp_calls": self.calls, "mcp_failures": self.failures, "mcp_sessions": len(self.sessions)}


def mcp_measure(paths: list[Path], version: str, window: dict[str, int]) -> McpTally:
    tally = McpTally(version, window)
    for path in paths:
        tally.scan(path)
    return tally


def sha256_of(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def git_sha(ref: str, repo: Path) -> str | None:
    done = subprocess.run(
        ["git", "-C", str(repo), "rev-parse", "--verify", "--quiet", f"{ref}^{{commit}}"],
        capture_output=True,
        text=True,
        check=False,
    )
    return done.stdout.strip() or None


def jsonl(path: Path) -> list[dict[str, Any]]:
    return [json.loads(line) for line in path.read_text("utf-8").splitlines() if line.strip()]


def is_strict(row: dict[str, Any], soft: set[str]) -> bool:
    """An expected caller the answer neither lists nor qualifies by anything beyond the `soft` hedges."""
    if row.get("prohibited"):
        return False
    return row["verdict"] == "FALSE-ABSENCE" or (row["verdict"] == "gap" and set(row["hedges"]) <= soft)


def ext_files(directory: Path, asked: str | None) -> tuple[str, dict[str, Any]]:
    """The judged commit and `ext.json`, counted in distinct (suite, case, raw) edges from the harness's
    `<suite>.jsonl` (answers) and `<suite>.judged.jsonl` (one row per expected edge and mode)."""
    policy = release_policy()["ext"]
    soft = set(policy["soft_hedges"])
    judged, strict, unanswered, builds, missing, read = 0, set(), set(), set(), [], []
    for suite in policy["suites"]:
        answers, verdicts = directory / f"{suite}.jsonl", directory / f"{suite}.judged.jsonl"
        rows = jsonl(verdicts) if answers.is_file() and verdicts.is_file() else []
        if not rows:
            missing.append(suite)
            continue
        read += [answers, verdicts]
        builds |= {
            str(line["answer"].get("provenance", {}).get("engine", {}).get("build"))
            for line in jsonl(answers)
            if line.get("answer")
        }
        judged += len(rows)
        strict |= {(suite, row["case"], row["raw"]) for row in rows if is_strict(row, soft)}
        unanswered |= {(suite, row["case"], row["raw"]) for row in rows if row["verdict"] == "no-answer"}
    sha = next(iter(builds), "")
    if len(builds) != 1 or not FULL_SHA.fullmatch(sha):
        raise SystemExit(f"ext: the answers must name one commit's build, they name: {', '.join(sorted(builds)) or 'none'}")
    if asked and asked != sha:
        raise SystemExit(f"ext: the answers were built from {sha}, not from {asked}")
    reviewed = {(row["suite"], row["case"], row["raw"]) for row in policy["reviewed"]}
    gone = [edge for edge in sorted(reviewed - strict) if edge[0] not in missing]
    for suite, case, raw in gone:
        print(f"ext: reviewed row no longer appears: {suite} {case}: {raw}", file=sys.stderr)
    body = {
        "judged": judged,
        "strict": len(strict),
        "unresolved_false_absences": [f"{suite} {case}: {raw}" for suite, case, raw in sorted(strict - reviewed)],
        "unanswered": [f"{suite} {case}: {raw}" for suite, case, raw in sorted(unanswered)],
        "missing_suites": missing,
        "gone": [f"{suite} {case}: {raw}" for suite, case, raw in gone],
    }
    reads = {"policy": policy_reads(), "suite_files": [{"name": path.name, "sha256": sha256_of(path)} for path in read]}
    return sha, {"ext.json": {**body, "reads": reads}}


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


def produce(
    gate: str,
    run_id: int | None,
    github: Github,
    also: tuple[int, ...] = (),
    reading: dict[str, Any] | None = None,
    reads: dict[str, Any] | None = None,
    sha: str | None = None,
    ref: str | None = None,
) -> tuple[str, dict[str, Any]]:
    """The judged commit and the files the gate reads, by path under the evidence directory.

    `also`: further runs of `precise`; `reading`, `reads`: the tier table reading and what it read (`tier_reading`); `sha`,
    `ref`: the commit and branch a round must have been made on. `precise` is judged at the commit its tier table was read
    at, and a run given must have been made on that commit.
    """
    github.read.clear()
    run = None
    if run_id is not None:
        run = github.run(run_id)
        run["databaseId"] = run_id
    judged = (reading or {}).get("tier_table_sha") or sha or (run or {}).get("headSha")
    if not judged:
        raise SystemExit(f"{gate}: nothing names the commit (no run, no --sha, no readable tier table)")
    if gate in RUN_WRITERS and sha and run["headSha"] != sha:
        raise SystemExit(f"run {run_id} was made on {run['headSha']}, not on {sha}")
    if gate == "precise" and run is not None and run["headSha"] != judged:
        raise SystemExit(f"run {run_id} was made on {run['headSha']}, the tier table was read at {judged}")
    if gate in RUN_WRITERS:
        body = RUN_WRITERS[gate](run, github)
        run_fields = {"run": run_id, "run_conclusion": run["conclusion"]} if gate == "ci" else {"run": run_id}
        files = {RUN_FILES[gate]: {**run_fields, **body}}
    elif gate == "precise":
        files = precise(run, github, run_id, also, reading, sha, ref)
    else:
        files = ROUND_WRITERS[gate](run, github, run_id, sha, ref)
    witnessed = {"policy": policy_reads(), **(reads or {}), "artifacts": list(github.read)}
    if run is not None:
        witnessed["run"] = {"id": run_id, "attempt": run.get("attempt"), "head_sha": run["headSha"]}
    return judged, {
        name: {**value, "reads": witnessed} if isinstance(value, dict) and "/" not in name else value
        for name, value in files.items()
    }


def soak_files(options: argparse.Namespace, sha: str) -> dict[str, Any]:
    fires = parse_hook_log(options.log, options.version)
    body = soak(fires, Path.home()) | {"version": options.version}
    for reached in body["looks"]:
        print(f"soak: look, this is no verdict: {reached}", file=sys.stderr)
    reads: dict[str, Any] = {"policy": policy_reads(), "hook_logs": [{"sha256": sha256_of(path)} for path in options.log]}
    if options.mcp_logs and fires:
        tally = mcp_measure(mcp_files(options.mcp_logs), options.version, body["window"])
        found = tally.counts()
        body |= found
        reads["mcp_logs"] = [{"sha256": sha256_of(path)} for path in sorted(tally.used)]
        reads["mcp_skipped"] = dict(tally.skipped)
        for reason, count in sorted(tally.skipped.items()):
            if count:
                print(f"mcp: skipped {count}: {reason}", file=sys.stderr)
        if not found:
            print(
                f"mcp: no call of {options.version} inside the window: mcp_calls, mcp_failures, mcp_sessions left out",
                file=sys.stderr,
            )
    return {"soak.json": {**body, "reads": reads}}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("gate", type=lambda name: name.replace("_", "-"), choices=[*RUN_WRITERS, *ROUND_WRITERS, "soak", "ext"])
    parser.add_argument("--run", type=int, action="append", help="the Actions run id (precise: one per blind set, same commit)")
    parser.add_argument("--out", type=Path, help="default: ~/diffctx-evidence/evidence/<sha>/")
    parser.add_argument("--repo", default=DEFAULT_REPO)
    parser.add_argument("--log", type=Path, action="append", default=[], help="soak: a hook log (repeatable, read in order)")
    parser.add_argument(
        "--mcp-logs",
        type=Path,
        action="append",
        default=[],
        help="soak: a directory or file of the MCP client's logs (repeatable)",
    )
    parser.add_argument("--dir", type=Path, help="ext: the directory holding the harness output")
    parser.add_argument("--version", help="soak: the installed version the log lines carry, e.g. 2.0.0-rc.2")
    parser.add_argument(
        "--sha",
        help="soak: the commit that version was built from (default: the tag v<version>); "
        "oracle, holdout, precise, ext: the commit judged",
    )
    parser.add_argument("--ref", help="oracle, holdout, precise: the branch the run must have been made on")
    parser.add_argument(
        "--binary",
        type=Path,
        help="precise: the diffctx binary whose phrasing is checked; it must be built from the judged commit",
    )
    parser.add_argument(
        "--git-dir",
        type=Path,
        default=Path.cwd(),
        help="a clone holding the commit: the tag of soak, the README and vocabulary of precise",
    )
    options = parser.parse_args(argv)
    gate = options.gate
    if gate == "soak":
        if not (options.log and options.version):
            parser.error("soak needs --log and --version")
        tagged = git_sha(f"v{options.version}", options.git_dir)
        sha = options.sha or tagged
        if not sha:
            parser.error(f"no tag v{options.version} here: pass --sha")
        if tagged and sha != tagged:
            parser.error(f"the tag v{options.version} is {tagged}, not --sha {sha}")
        files = soak_files(options, sha)
    elif gate == "ext":
        if not options.dir:
            parser.error("ext needs --dir")
        sha, files = ext_files(options.dir, options.sha)
    else:
        runs = options.run or []
        if not runs and not (gate == "precise" and options.sha):
            parser.error(f"{gate} needs --run" + (" or --sha" if gate == "precise" else ""))
        if len(runs) > 1 and gate != "precise":
            parser.error(f"{gate} reads one run")
        github = Github(options.repo)
        reading = reads = None
        if gate == "precise":
            judged = options.sha or github.run(runs[0])["headSha"]
            reading, reads = tier_reading(judged, options.git_dir, options.binary)
        sha, files = produce(gate, runs[0] if runs else None, github, tuple(runs[1:]), reading, reads, options.sha, options.ref)
    out = options.out or EVIDENCE_ROOT / sha
    for path in written(out, sha, files):
        print(path)
    return 0 if files else 1


if __name__ == "__main__":
    sys.exit(main())
