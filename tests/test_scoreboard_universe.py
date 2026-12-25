"""A CPU cell reads one universe: a rule file only the working tree carries makes it red, never a ratio.

Real git repositories, the real `same_universe.py` and the real `cells.sh` helper `cell_fixture` that `perf.sh` and
`gitcount.sh` call; the narrow fixture's fault (a `.diffctx/ignore` the analysed revision lacks) is rebuilt in a
temporary repository.
"""

import os
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
SCOREBOARD = ROOT / ".github" / "scoreboard"
GUARD = SCOREBOARD / "same_universe.py"
pytestmark = pytest.mark.skipif(os.name == "nt", reason="the scoreboard scripts are POSIX bash")


def git(repo: Path, *args: str) -> str:
    env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
    done = subprocess.run(
        ["git", "-C", str(repo), "-c", "user.name=t", "-c", "user.email=t@t", *args],
        check=True,
        capture_output=True,
        text=True,
        env=env,
    )
    return done.stdout.strip()


def commit(repo: Path, files: dict[str, str], message: str) -> str:
    for rel, text in files.items():
        (repo / rel).parent.mkdir(parents=True, exist_ok=True)
        (repo / rel).write_text(text)
        git(repo, "add", rel)
    git(repo, "commit", "-m", message)
    return git(repo, "rev-parse", "HEAD")


@pytest.fixture
def repo(tmp_path: Path) -> tuple[Path, str, str]:
    root = tmp_path / "repo"
    root.mkdir()
    git(root, "init", "-q", "-b", "main")
    analysed = commit(root, {"src/a.py": "x = 1\n", ".gitignore": "*.log\n"}, "analysed")
    head = commit(root, {".diffctx/ignore": "src/\n"}, "adds the ignore")
    return root, analysed, head


def guard(checkout: Path, rev: str) -> subprocess.CompletedProcess:
    return subprocess.run([sys.executable, "-I", str(GUARD), str(checkout), rev], capture_output=True, text=True)


def cell_fixture(
    repo: Path, out: Path, fixture_sha: str, args: str, env: dict[str, str] | None = None
) -> subprocess.CompletedProcess:
    script = f'. "{SCOREBOARD}/cells.sh"; FIXTURE_SHA={fixture_sha}; cell_fixture "{repo}" "{out}" "{args}"'
    # cells.sh calls `python3`; a pod running the venv's pytest unactivated has none on PATH.
    env = {**(env or os.environ), "PATH": f"{Path(sys.executable).parent}{os.pathsep}{(env or os.environ)['PATH']}"}
    return subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=env)


def test_a_checkout_of_the_analysed_revision_is_one_universe(repo: tuple[Path, str, str]) -> None:
    root, analysed, _ = repo
    git(root, "checkout", "-q", analysed)
    assert guard(root, analysed).returncode == 0


def test_a_working_tree_diffctx_ignore_the_analysed_revision_lacks_is_red(repo: tuple[Path, str, str]) -> None:
    root, analysed, head = repo
    assert git(root, "rev-parse", "HEAD") == head
    done = guard(root, analysed)
    assert done.returncode == 1
    assert ".diffctx/ignore: in the working tree only" in done.stderr


def test_an_untracked_ignore_and_a_changed_gitignore_are_red(repo: tuple[Path, str, str]) -> None:
    root, analysed, _ = repo
    git(root, "checkout", "-q", analysed)
    (root / "sub" / ".diffctx").mkdir(parents=True)
    (root / "sub" / ".diffctx" / "ignore").write_text("*\n")
    (root / ".gitignore").write_text("*.log\n*.py\n")
    done = guard(root, analysed)
    assert done.returncode == 1
    assert "sub/.diffctx/ignore: in the working tree only" in done.stderr
    assert ".gitignore: contents differ" in done.stderr


def test_a_working_tree_only_info_exclude_rule_is_red(repo: tuple[Path, str, str]) -> None:
    root, analysed, _ = repo
    git(root, "checkout", "-q", analysed)
    exclude = root / ".git" / "info" / "exclude"
    exclude.parent.mkdir(exist_ok=True)
    exclude.write_text("# comment\nsrc/\n")
    assert "'src/'" in guard(root, analysed).stderr


def test_a_cell_reads_a_checkout_of_the_end_of_its_range(repo: tuple[Path, str, str], tmp_path: Path) -> None:
    root, analysed, head = repo
    done = cell_fixture(root, tmp_path / "out", head, f"--diff {analysed}..{analysed} --mode impact")
    assert done.returncode == 0, done.stderr
    checkout = Path(done.stdout.strip())
    assert checkout.name == f"fixture-{analysed}"
    assert git(checkout, "rev-parse", "HEAD") == analysed
    assert not (checkout / ".diffctx" / "ignore").exists()


def test_a_cell_without_a_range_reads_the_fixture_commit(repo: tuple[Path, str, str], tmp_path: Path) -> None:
    root, _, head = repo
    done = cell_fixture(root, tmp_path / "out", head, "--symbol run")
    assert done.returncode == 0, done.stderr
    assert Path(done.stdout.strip()).name == f"fixture-{head}"


def test_a_cell_whose_checkout_gains_a_rule_file_is_red(repo: tuple[Path, str, str], tmp_path: Path) -> None:
    root, analysed, head = repo
    out = tmp_path / "out"
    args = f"--diff {analysed}..{analysed} --mode impact"
    checkout = Path(cell_fixture(root, out, head, args).stdout.strip())
    (checkout / ".diffctx").mkdir()
    (checkout / ".diffctx" / "ignore").write_text("src/\n")
    again = cell_fixture(root, out, head, args)
    assert again.returncode == 1
    assert "not one universe" in again.stderr
    assert again.stdout == ""


def test_a_fresh_cell_fixture_is_settled_before_its_first_reader(repo: tuple[Path, str, str], tmp_path: Path) -> None:
    root, _, head = repo
    untracked_cache = {
        **os.environ,
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_CONFIG_SYSTEM": "/dev/null",
        "GIT_CONFIG_COUNT": "1",
        "GIT_CONFIG_KEY_0": "core.untrackedCache",
        "GIT_CONFIG_VALUE_0": "true",
    }
    done = cell_fixture(root, tmp_path / "out", head, "--symbol run", untracked_cache)
    assert done.returncode == 0, done.stderr
    checkout = Path(done.stdout.strip())
    index = Path(git(checkout, "rev-parse", "--path-format=absolute", "--git-path", "index"))
    settled = index.read_bytes()
    subprocess.run(["git", "-C", str(checkout), "status", "--porcelain"], check=True, capture_output=True, env=untracked_cache)
    assert index.read_bytes() == settled
