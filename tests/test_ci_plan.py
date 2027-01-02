import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import pytest
import yaml

PROJECT_ROOT = Path(__file__).parent.parent
SCRIPT = PROJECT_ROOT / ".github/scripts/ci-plan.py"
PLATFORM_FILES = PROJECT_ROOT / ".github/scripts/ci-platform-files.txt"
PLATFORM_GREP = (
    r"sys\.platform|os\.name|platform\.system|cfg\((not\()?(windows|unix)|cfg\(target_os"
    r"|cfg_attr\((windows|unix|target_os)|target_family|cfg!\((windows|unix|target_os)"
)
pytestmark = pytest.mark.skipif(sys.platform == "win32", reason="the planner, plan.yml and the gate run only on Linux runners")

AREAS = ("rust", "python", "docker", "packaging", "site", "action", "platform")
# The checks branch protection requires of main (gh api .../branches/main/protection/required_status_checks).
REQUIRED_OF_MAIN = {
    "Lint & Type Check",
    "Pre-commit hooks",
    "Rust diffctx tests",
    "Architecture & Import Contracts",
}


def plan(paths: list[str], event: str = "pull_request", base_ref: str = "next", body: str = "", **flags: str) -> dict:
    args = [sys.executable, "-I", str(SCRIPT), "--event", event, "--base-ref", base_ref, "--stdin"]
    for flag, value in flags.items():
        args += [f"--{flag.replace('_', '-')}", value]
    run = subprocess.run(
        args, input="\n".join(paths), capture_output=True, text=True, check=True, env={"CI_PLAN_BODY": body, "PATH": ""}
    )
    return dict(line.split("=", 1) for line in run.stdout.splitlines())


def areas(out: dict) -> set[str]:
    return {a for a in (*AREAS, "docs_only") if out[a] == "true"}


def cells(out: dict) -> set[tuple[str, str]]:
    """The (os, python) cells of ci.yml's `test` matrix the plan leaves."""
    exclude = json.loads(out["test_exclude"])
    include = json.loads(out["test_include"])
    product = {
        (o, v)
        for o in ("ubuntu-latest", "macos-latest", "windows-latest")
        for v in ("3.11", "3.12", "3.13", "3.14")
        if not any(all({"os": o, "python-version": v}[k] == x for k, x in e.items()) for e in exclude)
    }
    return product | {(i["os"], i["python-version"]) for i in include}


def test_a_rust_only_change_runs_the_rust_jobs_and_the_extension_tests_on_linux():
    out = plan(["crates/diffctx-select/src/lib.rs", "tests/cases/impact/rust/x.yaml"])
    assert out["full"] == "false"
    assert areas(out) == {"rust", "packaging"}
    assert cells(out) == {("ubuntu-latest", "3.12")}
    assert json.loads(out["os"]) == ["ubuntu-latest"]


def test_a_working_run_names_the_identity_groups_of_the_cases_it_touches():
    """A case added without an account and without its row is found only by its group (fj#383)."""
    touched = [
        "tests/cases/impact/config/a_new_case.yaml",
        "tests/cases/symbol/python/nested/another.yml",
        "tests/cases/impact/config/second.yaml",
        "tests/cases/diff/algorithm/not_measured.yaml",
        "tests/cases/impact/SCHEMA.md",
        "crates/diffctx-select/src/lib.rs",
    ]
    assert plan(touched)["identity_languages"] == "config,python"
    assert plan(["crates/diffctx-select/src/lib.rs"])["identity_languages"] == ""
    assert plan(touched, base_ref="main")["identity_languages"] == ""


def test_a_python_only_change_skips_the_rust_jobs():
    out = plan(["src/diffctx/cli.py", "tests/test_cli.py"])
    assert areas(out) == {"python", "action"}
    assert cells(out) == {("ubuntu-latest", "3.12")}


def test_a_docs_only_change_runs_no_area():
    out = plan(["docs/architecture/repository-layout.md", "CONTRIBUTING.md", ".github/PULL_REQUEST_TEMPLATE.md"])
    assert areas(out) == {"docs_only"}


def test_a_doc_a_test_reads_is_not_docs_only():
    out = plan(["README.md"])
    assert {"python", "docker", "packaging"} <= areas(out)
    assert {"python", "site"} <= areas(plan(["docs/product/cli.md"]))
    assert "docs_only" not in areas(out)
    assert {"python"} <= areas(plan(["AGENTS.md"]))


@pytest.mark.parametrize("path", ["crates/diffctx-answer/src/impact/unanalysed.rs", "crates/diffctx-graph/src/core.rs"])
def test_a_change_to_the_answer_or_graph_crate_runs_every_system(path):
    """Native fragment paths reach their code with no cfg(windows) to list it (fj#383)."""
    out = plan([path])
    assert out["platform"] == "true"
    assert json.loads(out["os"]) == ["ubuntu-latest", "macos-latest", "windows-latest"]


def test_a_platform_file_runs_every_system_with_one_interpreter():
    out = plan(["src/diffctx/clipboard.py"])
    assert "platform" in areas(out)
    assert cells(out) == {(o, "3.12") for o in ("ubuntu-latest", "macos-latest", "windows-latest")}
    assert json.loads(out["os"]) == ["ubuntu-latest", "macos-latest", "windows-latest"]


@pytest.mark.parametrize(
    "path",
    [
        ".github/workflows/ci.yml",
        ".github/workflows/action-smoke.yml",
        ".github/scripts/ci-plan.py",
        ".github/scripts/class-test.sh",
        "scripts/cargo-test-suites.sh",
    ],
)
def test_a_change_to_the_ci_itself_runs_every_area(path):
    out = plan([path])
    assert areas(out) == set(AREAS)
    assert out["full"] == "false"


def test_another_workflow_is_read_by_the_python_tests_and_nothing_else():
    assert areas(plan([".github/workflows/cd.yml"])) == {"python"}


def test_a_file_no_table_names_runs_the_python_jobs():
    assert "python" in areas(plan(["some/new/place/file.txt"]))


def test_a_range_that_cannot_be_read_runs_everything():
    run = subprocess.run(
        [sys.executable, "-I", str(SCRIPT), "--event", "pull_request", "--base-ref", "next", "--head", "deadbeef"],
        capture_output=True,
        text=True,
        check=True,
        cwd=PROJECT_ROOT,
        env={"PATH": "/usr/bin:/bin"},
    )
    out = dict(line.split("=", 1) for line in run.stdout.splitlines())
    assert areas(out) == set(AREAS)


@pytest.mark.parametrize(
    ("event", "kwargs"),
    [
        ("pull_request", {"base_ref": "main"}),
        ("pull_request", {"base_ref": "next", "body": "Class test: x\n\nCI: full\n"}),
        ("pull_request", {"base_ref": "next", "body": "ci:  Full"}),
        ("push", {"ref": "refs/heads/main"}),
        ("push", {"ref": "refs/tags/v2.0.0"}),
        ("schedule", {}),
        ("workflow_dispatch", {}),
    ],
)
def test_the_full_set_runs_every_job_on_every_system(event, kwargs):
    out = plan(["docs/architecture/repository-layout.md"], event=event, **kwargs)
    assert out["full"] == "true"
    assert areas(out) == set(AREAS)
    assert json.loads(out["os"]) == ["ubuntu-latest", "macos-latest", "windows-latest"]


@pytest.mark.parametrize(
    ("event", "kwargs"),
    [
        ("pull_request", {"base_ref": "next"}),
        ("pull_request", {"base_ref": "next", "body": "Run CI: fully later"}),
        ("pull_request", {"base_ref": "ci/other"}),
        ("push", {"ref": "refs/heads/probe/x"}),
    ],
)
def test_a_working_run_is_everything_else(event, kwargs):
    assert plan(["docs/architecture/repository-layout.md"], event=event, **kwargs)["full"] == "false"


def test_the_full_matrix_of_a_pull_request_into_main_holds_every_interpreter_on_every_system_and_an_arm_leg():
    left = cells(plan(["src/diffctx/cli.py"], base_ref="main"))
    every = {(o, v) for o in ("ubuntu-latest", "macos-latest", "windows-latest") for v in ("3.11", "3.12", "3.13", "3.14")}
    assert every <= left
    assert ("windows-11-arm", "3.13") in left


def test_a_push_or_a_plain_dispatch_runs_one_interpreter_on_macos():
    for event, extra in (("push", {"ref": "refs/heads/main"}), ("workflow_dispatch", {})):
        macos = {v for o, v in cells(plan([], event=event, **extra)) if o == "macos-latest"}
        assert macos == {"3.13"}, event
    macos = {v for o, v in cells(plan([], event="workflow_dispatch", full_input="true")) if o == "macos-latest"}
    assert macos == {"3.11", "3.12", "3.13", "3.14"}


def test_an_empty_change_runs_everything():
    assert areas(plan([])) == set(AREAS)


@pytest.mark.skipif(shutil.which("git") is None, reason="reads a real git history")
def test_the_range_is_what_the_head_changes_since_the_merge_base(tmp_path):
    def git(*args: str) -> str:
        return subprocess.run(
            ["git", "-c", "user.name=t", "-c", "user.email=t@t", *args],
            cwd=tmp_path,
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()

    git("init", "-q", "-b", "main")
    (tmp_path / "README.md").write_text("x\n", encoding="utf-8")
    git("add", "-A")
    git("commit", "-q", "-m", "base")
    fork = git("rev-parse", "HEAD")
    git("update-ref", "refs/remotes/origin/main", fork)
    git("switch", "-q", "-c", "work")
    (tmp_path / "crates").mkdir()
    (tmp_path / "crates/x.rs").write_text("fn main() {}\n", encoding="utf-8")
    git("add", "-A")
    git("commit", "-q", "-m", "rust")
    head = git("rev-parse", "HEAD")
    git("switch", "-q", "main")
    (tmp_path / "src").mkdir()
    (tmp_path / "src/later.py").write_text("x = 1\n", encoding="utf-8")
    git("add", "-A")
    git("commit", "-q", "-m", "main moves on")
    moved = git("rev-parse", "HEAD")

    def run(*args: str) -> dict:
        out = subprocess.run(
            [sys.executable, "-I", str(SCRIPT), *args], cwd=tmp_path, capture_output=True, text=True, check=True
        ).stdout
        return dict(line.split("=", 1) for line in out.splitlines())

    # base...head leaves what main did meanwhile out of the count.
    out = run("--event", "pull_request", "--base-ref", "next", "--base", moved, "--head", head)
    assert areas(out) == {"rust", "packaging"}
    # a push that opens a branch (an all-zero `before`) is read against main.
    out = run("--event", "push", "--ref", "refs/heads/probe/x", "--base", "0" * 40, "--head", head)
    assert areas(out) == {"rust", "packaging"}


@pytest.mark.skipif(shutil.which("git") is None, reason="reads the tree")
def test_every_file_that_branches_on_the_platform_is_in_the_table():
    """A new `sys.platform` or `cfg(windows)` outside the table would run no system but Linux."""
    probe = subprocess.run(["git", "rev-parse", "--git-dir"], cwd=PROJECT_ROOT, capture_output=True, check=False)
    if probe.returncode != 0:
        pytest.skip("not a git checkout")
    hits = subprocess.run(
        [
            "git",
            "grep",
            "-l",
            "-E",
            PLATFORM_GREP,
            "--",
            ".",
            ":!tests/cases",
            ":!datasets",
            ":!*.md",
            ":!*.lock",
            ":!tests/test_ci_plan.py",
            f":!{PLATFORM_FILES.relative_to(PROJECT_ROOT)}",
        ],
        cwd=PROJECT_ROOT,
        capture_output=True,
        text=True,
        check=False,
    ).stdout.split()
    assert hits
    table = [
        line.strip()
        for line in PLATFORM_FILES.read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.startswith("#")
    ]
    spec = importlib_script()
    missing = sorted(h for h in hits if not spec.matches(h, table))
    assert not missing, f"add to {PLATFORM_FILES.name}: {missing}"
    stale = sorted(t for t in table if "*" not in t and not (PROJECT_ROOT / t).exists())
    assert not stale, f"named in {PLATFORM_FILES.name} but gone: {stale}"


def importlib_script():
    import importlib.util

    spec = importlib.util.spec_from_file_location("ci_plan", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _ci() -> dict:
    return yaml.safe_load((PROJECT_ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))["jobs"]


def test_every_ci_job_waits_for_the_plan_or_runs_whatever_the_change():
    """A job added without a gate would run on every working run again."""
    always = {"plan", "pre-commit", "release-tags", "class-test"}
    ungated = {name for name, job in _ci().items() if name not in always and "plan" not in _needs(job)}
    assert not ungated, sorted(ungated)


def _needs(job: dict) -> list[str]:
    needs = job.get("needs", [])
    return [needs] if isinstance(needs, str) else needs


def test_the_checks_main_requires_keep_their_names_and_run_on_a_full_run():
    jobs = _ci()
    names = {job.get("name", "") for job in jobs.values()}
    assert REQUIRED_OF_MAIN <= {n.replace("${{ matrix.label }}", "") for n in names}
    for key in ("lint-type-check", "architecture-checks", "rust-diffctx-test"):
        assert re.search(r"needs\.plan\.outputs\.(python|rust) == 'true'", jobs[key]["if"]), key
    assert "if" not in jobs["pre-commit"]


def _plan_step() -> dict:
    workflow = yaml.safe_load((PROJECT_ROOT / ".github/workflows/plan.yml").read_text(encoding="utf-8"))
    steps = workflow["jobs"]["plan"]["steps"]
    return next(step for step in steps if step.get("id") == "plan")


def test_the_plan_checks_out_the_commit_the_workflow_runs_from():
    """A pull request's head may predate the script; the merge commit carries the base's copy."""
    workflow = yaml.safe_load((PROJECT_ROOT / ".github/workflows/plan.yml").read_text(encoding="utf-8"))
    checkout = next(s for s in workflow["jobs"]["plan"]["steps"] if str(s.get("uses", "")).startswith("actions/checkout@"))
    assert checkout["with"]["ref"] == "${{ github.sha }}"
    assert checkout["with"]["fetch-depth"] == 0
    assert _plan_step()["env"]["HEAD"] == "${{ github.event.pull_request.head.sha || github.sha }}"


@pytest.mark.skipif(shutil.which("bash") is None, reason="the step is a bash script")
def test_a_plan_that_cannot_run_falls_back_to_the_full_set_without_the_script(tmp_path):
    """Run from a directory with no script: the step must still print what the script prints for a full run."""
    script = _plan_step()["run"]
    assert script.count("python3 ") == 1
    output = tmp_path / "github_output"
    output.touch()
    env = {
        "PATH": os.environ["PATH"],
        "EVENT": "push",
        "REF": "refs/heads/x",
        "FULL_INPUT": "false",
        "GITHUB_OUTPUT": str(output),
    }
    subprocess.run(["bash", "-e", "-c", script], cwd=tmp_path, env=env, capture_output=True, check=True)
    full = subprocess.run(
        [sys.executable, "-I", str(SCRIPT), "--event", "workflow_dispatch", "--full-input", "true"],
        capture_output=True,
        text=True,
        check=True,
        env={"CI_PLAN_BODY": "", "PATH": ""},
    ).stdout
    assert output.read_text(encoding="utf-8") == full


def test_the_class_test_judges_the_head_by_the_gate_of_the_merge_commit():
    job = _ci()["class-test"]
    checkout = next(s for s in job["steps"] if str(s.get("uses", "")).startswith("actions/checkout@"))
    assert checkout["with"]["ref"] == "${{ github.event.pull_request.head.sha }}"
    runs = [s["run"] for s in job["steps"] if "run" in s]
    assert any('git show "$GITHUB_SHA:.github/scripts/class-test.sh"' in run for run in runs)
    gate = [run for run in runs if "class-test.sh" in run and "git show" not in run]
    assert gate == ['bash "$RUNNER_TEMP/class-test.sh"']


def test_the_identity_corpus_job_runs_for_a_platform_file_or_a_touched_case():
    job = _ci()["identity-corpus"]
    assert "needs.plan.outputs.identity_languages != ''" in job["if"]
    assert "needs.plan.outputs.rust == 'true'" in job["if"]
    step = next(s for s in job["steps"] if s.get("name") == "Run the identity corpus")
    assert step["env"]["LANGUAGES"] == "${{ needs.plan.outputs.identity_languages }}"
    assert "corpus::" in step["run"]
    workflow = yaml.safe_load((PROJECT_ROOT / ".github/workflows/plan.yml").read_text(encoding="utf-8"))
    assert "identity_languages" in workflow["on"]["workflow_call"]["outputs"]


@pytest.mark.skipif(shutil.which("bash") is None, reason="the step is a bash script")
@pytest.mark.parametrize(
    ("last_reason", "exact", "saves"),
    [("ok", "", "true"), ("indexer exited 1: broken", "", "true"), ("refused", "", "false"), ("ok", "true", "false")],
)
def test_the_oracle_never_caches_an_index_cut_short_by_a_refused_download(tmp_path, last_reason, exact, saves):
    """The entry's key is final: a later run that hits it saves nothing, so an incomplete one would stay incomplete."""
    refused = re.search(r'^RATE_LIMITED_REASON = "(.+?)"', (PROJECT_ROOT / "eval/oracle/indexing.py").read_text("utf-8"), re.M)
    assert refused
    reasons = ["ok", refused.group(1) if last_reason == "refused" else last_reason]
    (tmp_path / "index-restored").touch()
    for commit, reason in enumerate(reasons):
        slot = tmp_path / "cache/index/repo" / str(commit) / "scip-1"
        slot.mkdir(parents=True)
        (slot / "meta.json").write_text(json.dumps({"ok": reason == "ok", "reason": reason}, indent=2), encoding="utf-8")
    workflow = yaml.safe_load((PROJECT_ROOT / ".github/workflows/oracle.yml").read_text(encoding="utf-8"))
    step = next(s for s in workflow["jobs"]["measure"]["steps"] if s.get("id") == "index-changes")
    env = {
        "PATH": os.environ["PATH"],
        "RUNNER_TEMP": str(tmp_path),
        "ORACLE_CACHE": str(tmp_path / "cache"),
        "EXACT": exact,
        "MATCHED": "",
        "GITHUB_OUTPUT": str(tmp_path / "output"),
        "GITHUB_STEP_SUMMARY": str(tmp_path / "summary"),
    }
    script = step["run"].replace("${{ matrix.repo }}", "repo")
    subprocess.run(["bash", "-eo", "pipefail", "-c", script], env=env, check=True)
    assert (tmp_path / "output").read_text(encoding="utf-8") == f"save={saves}\n"


FULL_RUN_JOBS = [*(f"Rust diffctx tests ({o}-latest, YAML corpus)" for o in ("macos", "windows")), "Pre-commit hooks"]
PR_RUN_JOBS = ["test (macos-latest, 3.12)", "Rust diffctx tests (macos-latest, YAML corpus)", "Pre-commit hooks"]
PUSH_RUN_JOBS = ["test (macos-latest, 3.13)", "Rust diffctx tests (macos-latest, platform)", "Pre-commit hooks"]


def _jobs(names: list[str], conclusion: str = "success") -> dict:
    return {"jobs": [{"name": n, "conclusion": conclusion} for n in names]}


def _runs(*ids: int) -> dict:
    return {"workflow_runs": [{"id": i} for i in ids]}


def _scheduled(tmp_path: Path, answers: dict[str, object], repo: str = "o/r") -> dict:
    """The nightly plan with a `gh` that answers the runs API from `answers` (path fragment -> JSON; others fail)."""
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    cases = []
    for i, (needle, body) in enumerate(answers.items()):
        (tmp_path / f"a{i}.json").write_text(json.dumps(body), encoding="utf-8")
        cases.append(f'  *"{needle}"*) /bin/cat "{tmp_path}/a{i}.json" ;;')
    stub = bin_dir / "gh"
    stub.write_text('#!/bin/sh\ncase "$2" in\n' + "\n".join(cases) + "\n  *) exit 1 ;;\nesac\n", encoding="utf-8")
    stub.chmod(0o755)
    run = subprocess.run(
        [sys.executable, "-I", str(SCRIPT), "--event", "schedule", "--head", "abc123", "--repo", repo, "--stdin"],
        input="docs/architecture/repository-layout.md",
        capture_output=True,
        text=True,
        check=True,
        env={"CI_PLAN_BODY": "", "PATH": str(bin_dir)},
    )
    return dict(line.split("=", 1) for line in run.stdout.splitlines())


def test_the_schedule_plans_nothing_when_a_full_run_of_the_commit_is_green(tmp_path):
    answers = {
        "head_sha=abc123&status=success": _runs(1, 2),
        "runs/1/jobs": _jobs(PUSH_RUN_JOBS),
        "runs/2/jobs": _jobs(FULL_RUN_JOBS),
    }
    out = _scheduled(tmp_path, answers)
    assert out["full"] == "false"
    assert areas(out) == set()
    assert out["test_exclude"] == out["test_include"] == "[]"


@pytest.mark.parametrize(
    "answers",
    [
        {"head_sha=abc123&status=success": _runs(1), "runs/1/jobs": _jobs(PUSH_RUN_JOBS)},
        {"head_sha=abc123&status=success": _runs(1), "runs/1/jobs": _jobs(PR_RUN_JOBS)},
        {"head_sha=abc123&status=success": _runs()},
        {"head_sha=abc123&status=success": _runs(1), "runs/1/jobs": _jobs(FULL_RUN_JOBS, "skipped")},
        {"head_sha=abc123&status=success": _runs(1)},
        {"head_sha=abc123&status=success": {"message": "Bad credentials"}},
        {"head_sha=abc123&status=success": ["not", "an", "object"]},
        {},
    ],
    ids=[
        "push-run-only",
        "no-windows-corpus",
        "no-run",
        "legs-skipped",
        "jobs-api-fails",
        "error-body",
        "unreadable",
        "api-fails",
    ],
)
def test_the_schedule_runs_the_full_set_unless_a_full_run_of_the_commit_is_green(tmp_path, answers):
    out = _scheduled(tmp_path, answers)
    assert out["full"] == "true"
    assert areas(out) == set(AREAS)


def test_the_schedule_without_a_repository_runs_the_full_set(tmp_path):
    answers = {"head_sha=abc123&status=success": _runs(1), "runs/1/jobs": _jobs(FULL_RUN_JOBS)}
    assert _scheduled(tmp_path, answers, repo="")["full"] == "true"


def test_only_the_schedule_asks_the_runs_api():
    """No `gh` is on PATH here: a push to main or a pull request never reads the API and plans as before."""
    paths = ["docs/architecture/repository-layout.md"]
    assert plan(paths, event="push", ref="refs/heads/main", head="abc123", repo="o/r")["full"] == "true"
    assert plan(paths, base_ref="next", head="abc123", repo="o/r")["full"] == "false"
