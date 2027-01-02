#!/usr/bin/env python3
"""Decide what a CI run needs from the event and the files the change touches.

A full run (push to main or a tag, a pull request into main, the schedule, a
dispatch, a pull request body line `CI: full`) runs every job on every platform.
A working run (a pull request into any other branch, a push to any other branch)
runs the areas the change touches, on Linux and one Python, unless a file that
branches on the platform changed. Prints `key=value` lines for $GITHUB_OUTPUT.

    ci-plan.py --event pull_request --base-ref next --base SHA --head SHA
    git diff --name-only A...B | ci-plan.py --event push --ref refs/heads/x --stdin

A working run whose diff touches a corpus case (`tests/cases/{impact,symbol}/<language>/`) also
names those languages, so the identity corpus measures their groups even without a platform file.

The nightly schedule plans nothing when a successful `ci.yml` run on the same commit already ran
the legs only the nightly set has (`FULL_ONLY_JOBS`): a dispatch with `full` or a release. A pull
request into main runs no corpus on macOS or Windows, so it never stands in for the night.

Any doubt runs more: an unreadable range, an empty one, a file no table names, an answer of the
runs API that is missing or cannot be read.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

PLATFORM_FILES = Path(__file__).with_name("ci-platform-files.txt")

# Prose that no test or job reads: a change made of these alone runs pre-commit and lint.
PROSE = (
    "docs/architecture/**",
    "docs/engineering/**",
    "docs/demo/**",
    "paper/**",
    "BENCHMARKS.md",
    "CLAUDE.md",
    "COMPARISON.md",
    "CONTRIBUTING.md",
    "MIGRATION.md",
    ".github/ISSUE_TEMPLATE/**",
    ".github/PULL_REQUEST_TEMPLATE.md",
)

# Rust source and the corpus its suites read: no Python linter or type checker looks at it.
RUST_ONLY = (
    "crates/**",
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "deny.toml",
    ".cargo/**",
    "tests/cases/**",
)
RUST_ALSO = ("budget.toml", "schemas/**")

# The CI itself and the files its jobs are built from: a change to one runs everything.
CI_SELF = (
    ".github/workflows/ci.yml",
    ".github/workflows/plan.yml",
    ".github/workflows/action-smoke.yml",
    ".github/scripts/ci-plan.py",
    ".github/scripts/ci-platform-files.txt",
    ".github/scripts/class-test.sh",
    "scripts/cargo-test-suites.sh",
)

MANIFESTS = ("Cargo.toml", "Cargo.lock", "crates/*/Cargo.toml", "rust-toolchain.toml")
DOCKER = ("Dockerfile", ".dockerignore", "LICENSE.md", "README.md", *MANIFESTS)
PACKAGING = ("crates/**", "LICENSE.md", "README.md", *MANIFESTS)
ACTION = (
    "action.yml",
    "src/**",
    "pyproject.toml",
    "uv.lock",
    ".github/scripts/pr-review-summary.sh",
    *MANIFESTS,
)
# The landing page and every doc the suites read; the prose above is the rest of docs/.
SITE = ("docs/**", "tests/test_docs_pwa.py")

# The identity corpus measures one group per language directory of these modes.
IDENTITY_CASE = re.compile(r"tests/cases/(?:impact|symbol)/([^/]+)/.+\.ya?ml\Z")

AREAS = ("rust", "python", "docker", "packaging", "site", "action", "platform")
ALL_OS = ["ubuntu-latest", "macos-latest", "windows-latest"]
ARM_LEGS = [
    {"os": "ubuntu-22.04-arm", "python-version": "3.13"},
    {"os": "windows-11-arm", "python-version": "3.13"},
]
WORKING_PYTHON = "3.12"
OTHER_PYTHONS = ("3.11", "3.13", "3.14")
# Legs no push or pull request runs (tests/test_ci_runs_every_suite.py): green means the full set was green.
FULL_ONLY_JOBS = frozenset(f"Rust diffctx tests ({name}-latest, YAML corpus)" for name in ("macos", "windows"))


def _regex(pattern: str) -> re.Pattern[str]:
    out = ""
    i = 0
    while i < len(pattern):
        if pattern.startswith("**", i):
            out += ".*"
            i += 2
        elif pattern[i] == "*":
            out += "[^/]*"
            i += 1
        else:
            out += re.escape(pattern[i])
            i += 1
    return re.compile(out + r"\Z")


def matches(path: str, patterns: tuple[str, ...] | list[str]) -> bool:
    return any(_regex(p).match(path) for p in patterns)


def platform_patterns() -> list[str]:
    lines = PLATFORM_FILES.read_text(encoding="utf-8").splitlines()
    return [line.strip() for line in lines if line.strip() and not line.lstrip().startswith("#")]


def wants_full(body: str) -> bool:
    return re.search(r"(?im)^\s*CI:\s*full\b", body) is not None


def is_full(event: str, ref: str, base_ref: str, body: str) -> bool:
    if event == "pull_request":
        return base_ref == "main" or wants_full(body)
    if event == "push":
        return ref == "refs/heads/main" or ref.startswith("refs/tags/")
    return True


def areas_of(paths: list[str]) -> dict[str, bool]:
    platform_files = platform_patterns()
    if not paths:
        return dict.fromkeys(AREAS, True) | {"docs_only": False}
    if any(matches(p, CI_SELF) for p in paths):
        return dict.fromkeys(AREAS, True) | {"docs_only": False}
    rest = [p for p in paths if not matches(p, PROSE)]
    rust_only = [p for p in rest if matches(p, RUST_ONLY)]
    return {
        "docs_only": not rest,
        "rust": any(matches(p, RUST_ONLY + RUST_ALSO) for p in rest),
        # What is neither prose nor Rust is Python's: the tests read workflows, manifests and docs.
        "python": len(rust_only) < len(rest),
        "docker": any(matches(p, DOCKER) for p in rest),
        "packaging": any(matches(p, PACKAGING) for p in rest),
        "site": any(matches(p, SITE) for p in rest),
        "action": any(matches(p, ACTION) for p in rest),
        "platform": any(matches(p, platform_files) for p in rest),
    }


def identity_languages(paths: list[str]) -> str:
    """The corpus languages a change touches a case of, comma-separated: a case added without an
    account and without its row in identity_without_account.txt is found only by its group."""
    found = {m.group(1) for p in paths if (m := IDENTITY_CASE.match(p))}
    return ",".join(sorted(found))


def test_matrix(full: bool, platform: bool, event: str, full_input: bool) -> tuple[list[dict], list[dict]]:
    """The `exclude` and `include` of ci.yml's Python matrix (3 OS x 4 interpreters)."""
    on_python = [{"python-version": v} for v in OTHER_PYTHONS]
    if not full:
        off_os = [] if platform else [{"os": "macos-latest"}, {"os": "windows-latest"}]
        return [*off_os, *on_python], []
    # macOS has five slots for the account: a push or a plain dispatch runs one interpreter there.
    one_mac_python = event == "push" or (event == "workflow_dispatch" and not full_input)
    exclude = [{"os": "macos-latest", "python-version": v} for v in ("3.11", "3.12", "3.14")]
    return (exclude if one_mac_python else []), ARM_LEGS


def plan(
    event: str, ref: str, base_ref: str, body: str, paths: list[str] | None, full_input: bool, covered: bool = False
) -> dict[str, str]:
    if covered:
        nothing = dict.fromkeys(("full", *AREAS, "docs_only"), "false")
        return {**nothing, "os": json.dumps(ALL_OS[:1]), "test_exclude": "[]", "test_include": "[]", "identity_languages": ""}
    full = is_full(event, ref, base_ref, body)
    areas = dict.fromkeys(AREAS, True) | {"docs_only": False} if full or paths is None else areas_of(paths)
    exclude, include = test_matrix(full, areas["platform"], event, full_input)
    os_list = ALL_OS if full or areas["platform"] else ALL_OS[:1]
    out = {"full": full, **areas}
    return {
        **{k: str(v).lower() for k, v in out.items()},
        "os": json.dumps(os_list),
        "test_exclude": json.dumps(exclude),
        "test_include": json.dumps(include),
        "identity_languages": "" if full or paths is None else identity_languages(paths),
    }


def gh_api(path: str) -> dict | None:
    try:
        found = subprocess.run(["gh", "api", path], capture_output=True, text=True, check=False)
        return json.loads(found.stdout) if found.returncode == 0 else None
    except (OSError, ValueError):
        return None


def already_covered(repo: str, sha: str) -> bool:
    """Whether a green `ci.yml` run on `sha` held every leg of FULL_ONLY_JOBS; any doubt is False."""
    if not repo or not sha:
        return False
    runs = gh_api(f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}&status=success&per_page=100")
    try:
        for run in (runs or {}).get("workflow_runs", []):
            jobs = gh_api(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100") or {}
            green = {job["name"] for job in jobs.get("jobs", []) if job["conclusion"] == "success"}
            if FULL_ONLY_JOBS <= green:
                return True
    except (KeyError, TypeError, AttributeError):
        return False
    return False


def changed_paths(base: str, head: str) -> list[str] | None:
    """The files `base...head` changes; a push that opens a branch has no base and is read against main."""
    if not head:
        return None
    if not base or set(base) == {"0"}:
        found = subprocess.run(["git", "merge-base", "origin/main", head], capture_output=True, text=True, check=False)
        if found.returncode != 0:
            return None
        base = found.stdout.strip()
    diff = subprocess.run(["git", "diff", "--name-only", f"{base}...{head}"], capture_output=True, text=True, check=False)
    if diff.returncode != 0:
        return None
    return diff.stdout.splitlines()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--event", required=True)
    parser.add_argument("--ref", default="")
    parser.add_argument("--base-ref", default="")
    parser.add_argument("--base", default="")
    parser.add_argument("--head", default="")
    parser.add_argument("--repo", default="", help="owner/name, to ask the runs API on a schedule")
    parser.add_argument("--full-input", default="false")
    parser.add_argument("--stdin", action="store_true", help="read the changed paths from stdin")
    args = parser.parse_args()
    body = os.environ.get("CI_PLAN_BODY", "")
    full_input = args.full_input.lower() == "true"
    paths = sys.stdin.read().split("\n") if args.stdin else changed_paths(args.base, args.head)
    paths = [p for p in (paths or []) if p] if paths is not None else None
    covered = args.event == "schedule" and already_covered(args.repo, args.head)
    result = plan(args.event, args.ref, args.base_ref, body, paths, full_input, covered)
    for key, value in result.items():
        print(f"{key}={value}")
    kind = "full" if result["full"] == "true" else "no" if covered else "working"
    areas = ",".join(a for a in (*AREAS, "docs_only") if result[a] == "true")
    print(f"plan: {kind} run, {len(paths) if paths is not None else 'unknown'} files, areas: {areas}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
