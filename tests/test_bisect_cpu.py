"""The CPU bisection's pieces: the shard planner, the shard that cannot build, and the table that still forms.

The planner and the shard run for real over a real git repository; the table reads the jsons the shards write.
"""

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
SCOREBOARD = ROOT / ".github" / "scoreboard"
sys.path.insert(0, str(SCOREBOARD))
import bisect_table  # noqa: E402

needs_posix_tools = pytest.mark.skipif(
    os.name == "nt" or not shutil.which("jq") or not shutil.which("cargo"), reason="bash, jq and cargo"
)


def git(repo, *args):
    env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
    return subprocess.run(
        ["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", *args],
        cwd=repo,
        env=env,
        check=True,
        capture_output=True,
        text=True,
    ).stdout.strip()


def commit(repo, subject, files):
    for name, text in files.items():
        (repo / name).parent.mkdir(parents=True, exist_ok=True)
        (repo / name).write_text(text)
    git(repo, "add", "-A")
    git(repo, "commit", "-m", subject)
    return git(repo, "rev-parse", "HEAD")


@pytest.fixture
def repo(tmp_path):
    git(tmp_path, "init", "-b", "main")
    base = commit(tmp_path, "release 1.20.0", {"Cargo.toml": "[package]\n"})
    git(tmp_path, "tag", "v1.20.0")
    touching = commit(tmp_path, "rust change", {"Cargo.toml": "not a manifest\n"})
    commit(tmp_path, "docs only", {"README.md": "docs\n"})
    later = commit(tmp_path, "later rust change", {"crates/a/lib.rs": "fn main() {}\n"})
    return tmp_path, base, touching, later


def plan(path, asked):
    out = subprocess.run(["bash", SCOREBOARD / "bisect_plan.sh", asked], cwd=path, capture_output=True, text=True, check=True)
    assert out.stdout.startswith("matrix=")
    return json.loads(out.stdout.removeprefix("matrix="))


@needs_posix_tools
def test_the_default_plan_is_each_commit_since_1_20_0_that_touches_the_rust_build(repo):
    path, _, touching, later = repo
    assert plan(path, "") == {"include": [{"n": 0, "sha": touching}, {"n": 1, "sha": later}]}


@needs_posix_tools
def test_named_refs_are_taken_as_given_once_each(repo):
    path, base, touching, _ = repo
    assert plan(path, f"{touching[:9]},{base} {touching}") == {"include": [{"n": 0, "sha": touching}, {"n": 1, "sha": base}]}


@needs_posix_tools
def test_a_sha_that_does_not_build_is_a_shard_with_its_reason(repo, tmp_path_factory):
    path, _, touching, _ = repo
    work, dest = tmp_path_factory.mktemp("work"), tmp_path_factory.mktemp("dest") / "bisect-3.json"
    result = subprocess.run(
        ["bash", SCOREBOARD / "bisect_one.sh", "3", touching, "/nonexistent/diffctx", work / "w", dest],
        cwd=path,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0
    shard = json.loads(dest.read_text())
    assert shard["sha"] == touching and shard["n"] == 3 and shard["subject"] == "rust change"
    assert shard["error"].startswith("build failed") and "locate" not in shard


def measured(n, sha, locate, symbol):
    return {
        "sha": sha * 40,
        "n": n,
        "subject": f"epoch {n}",
        "locate": locate,
        "pack": 1.0,
        "impact": 1.1,
        "symbol": symbol,
        "control_drift": 0.0001,
    }


def test_the_table_forms_around_a_shard_that_failed_and_one_that_was_invalid(tmp_path):
    shards = [
        measured(0, "a", 1.0, 1.0),
        {"sha": "b" * 40, "n": 1, "subject": "old", "error": "build failed: error: no matching package"},
        measured(2, "c", 1.5, 0.9),
        {"sha": "d" * 40, "n": 3, "subject": "noisy", "control_drift": 0.03},
        measured(4, "e", 1.5, 1.8),
    ]
    for number in (4, 2, 0, 3, 1):  # written out of order
        (tmp_path / f"bisect-{number}.json").write_text(json.dumps(shards[number]))
    text = bisect_table.table(bisect_table.rows(tmp_path))
    lines = text.splitlines()
    assert [line.split(" | ")[0].strip("| ") for line in lines[2:7]] == ["0", "1", "2", "3", "4"]
    assert "build failed: error: no matching package" in lines[3]
    assert "INVALID: 1.20.0 differs from itself by 3.000%" in lines[5]
    # a step is taken against the last row that has numbers, not the failed one in between
    assert "| 1.5000 | 1.0000 | 1.1000 | 0.9000 | 1.5000 | 0.9000 |" in lines[4]
    assert "| 1.5000 | 1.0000 | 1.1000 | 1.8000 | 1.0000 | 2.0000 |" in lines[6]
    assert "Largest locate step: x1.5000 at " + "c" * 9 in text
    assert "Largest symbol step: x2.0000 at " + "e" * 9 in text


def test_a_table_of_nothing_measured_has_no_largest_step():
    assert "Largest" not in bisect_table.table([])


def annotated(*entries):
    head = "Ir  file:function\n" + "-" * 40 + "\n1,000,000 (100.0%)  PROGRAM TOTALS\n" + "-" * 40 + "\n"
    return head + "\n".join(f"{ir:,} (50.0%)  {name}" for ir, name in entries) + "\n"


def test_the_profile_names_functions_without_file_binary_or_hash_and_ranks_the_differences():
    a = annotated(
        (900, "/a/src/lib.rs:diffctx::select::run::h0123456789abcdef [/w/target-a/release/diffctx]"),
        (500, "???:diffctx::graph::edges [/w/target-a/release/diffctx]"),
        (100, "/rustc/x/vec.rs:alloc::vec::Vec<T>::push [/w/target-a/release/diffctx]"),
    )
    b = annotated(
        (1500, "/b/crates/c/lib.rs:diffctx::select::run::hfedcba9876543210 [/w/target/release/diffctx]"),
        (500, "/b/other.rs:diffctx::graph::edges'2 [/w/target/release/diffctx]"),
        (50, "/b/new.rs:diffctx::occurrence::scan [/w/target/release/diffctx]"),
    )
    assert bisect_table.inclusive(a) == {
        "diffctx::select::run": 900,
        "diffctx::graph::edges": 500,
        "alloc::vec::Vec<T>::push": 100,
    }
    lines = bisect_table.profile("cell", "a" * 40, "b" * 40, a, b, top=2, largest=3).splitlines()
    assert "| 900 | `diffctx::select::run` |" in lines
    assert "| 100 | `alloc::vec::Vec<T>::push` |" not in lines  # past the top 2
    assert lines[lines.index("| b - a | b / a | a | b | function |") + 2 :] == [
        "| +600 | 1.667 | 900 | 1,500 | `diffctx::select::run` |",
        "| -100 | 0.000 | 100 | 0 | `alloc::vec::Vec<T>::push` |",
        "| +50 | new | 0 | 50 | `diffctx::occurrence::scan` |",
    ]
