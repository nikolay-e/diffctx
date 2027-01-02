"""Untracked files are scanned before any size filter applies.

The scan needs a line count to synthesise a hunk, and it used to get one by
materialising the whole file with `read_to_string`. `max_changed_file_size` is
enforced later, in fragmentation, so a dirty tree holding a single multi-GB log
allocated all of it here just to reach `.lines().count()` — unbounded memory in
the phase that runs before any guard.

The count is now streamed. These tests pin the equivalence that makes that
substitution safe, because the two APIs disagree on nothing *only* if the edge
cases hold: a trailing newline, CRLF, an empty file, and invalid UTF-8, which
must keep rejecting the file outright rather than reporting a partial count.
"""

from __future__ import annotations

import subprocess
import sys
from pathlib import Path

import pytest

from tests.framework.pygit2_backend import Pygit2Repo


@pytest.fixture
def repo_with_untracked(tmp_path):
    def build(extra: dict[str, str | bytes]):
        repo = Pygit2Repo(tmp_path / f"r{len(extra)}{abs(hash(tuple(sorted(extra))))}")
        repo.add_file("src/app.py", "def run():\n    return 1\n")
        repo.commit("initial")
        # A real untracked source file alongside the case under test. Without
        # one, a case whose only untracked content yields no hunk exits through
        # the empty-state path and reports no changed files at all — which would
        # make these assertions pass or fail for an unrelated reason.
        (repo.path / "companion.py").write_text("def companion():\n    return 2\n")
        for name, content in extra.items():
            path = repo.path / name
            path.parent.mkdir(parents=True, exist_ok=True)
            if isinstance(content, bytes):
                path.write_bytes(content)
            else:
                path.write_text(content)
        return repo

    return build


def _changed_files(repo_path):
    from diffctx._native.pipeline import build_diff_context

    result = build_diff_context(repo_path, "HEAD", budget_tokens=8000)
    return set(result.get("inventory", {}).get("changed", {}).get("items") or [])


def _history_with_untracked(path: Path, commits: int) -> Pygit2Repo:
    repo = Pygit2Repo(path)
    for i in range(commits):
        repo.add_file("src/app.py", f"def run():\n    return {i}\n")
        repo.commit(f"commit {i}")
    subprocess.run(["git", "-C", str(repo.path), "checkout", "-q", "-B", "main"], check=True, capture_output=True)
    (repo.path / "helper.py").write_text("def helper():\n    return 2\n")
    return repo


@pytest.mark.parametrize("revision", ["HEAD", "HEAD~1", "main"])
def test_an_untracked_source_file_is_reported(tmp_path: Path, revision: str) -> None:
    from diffctx._native.pipeline import build_diff_context

    repo = _history_with_untracked(tmp_path / "repo", 2)
    result = build_diff_context(repo.path, revision, budget_tokens=8000)
    assert "helper.py" in set(result.get("inventory", {}).get("changed", {}).get("items") or [])
    assert result["provenance"]["input"]["working_tree"] is True


def test_a_committed_range_never_reports_untracked_files(tmp_path: Path) -> None:
    from diffctx._native.pipeline import build_diff_context

    repo = _history_with_untracked(tmp_path / "repo", 6)
    result = build_diff_context(repo.path, "HEAD~5..HEAD~3", budget_tokens=8000)
    assert set(result.get("inventory", {}).get("changed", {}).get("items") or []) == {"src/app.py"}


@pytest.mark.parametrize(
    "content",
    [
        pytest.param("one\ntwo\n", id="trailing-newline"),
        pytest.param("one\ntwo", id="no-trailing-newline"),
        pytest.param("one\r\ntwo\r\n", id="crlf"),
        pytest.param("\n", id="single-newline"),
    ],
)
def test_text_shapes_that_the_two_line_apis_could_disagree_on(repo_with_untracked, content):
    """`str::lines` and `BufRead::lines` must agree on every one of these, or the
    synthesised hunk length changes for ordinary files — not just huge ones."""
    repo = repo_with_untracked({"notes.txt": content})
    assert "notes.txt" in _changed_files(repo.path)


def test_an_empty_untracked_file_produces_no_hunk_but_is_still_listed(repo_with_untracked):
    """Zero lines means no hunk. The path is still reported, because the
    changed-files list comes from the untracked scan rather than from hunk
    emission — the two are independent and must stay that way."""
    repo = repo_with_untracked({"empty.txt": ""})
    assert "empty.txt" in _changed_files(repo.path)


def test_a_binary_untracked_file_is_rejected_not_partially_counted(repo_with_untracked):
    """Invalid UTF-8 must reject the file, exactly as `read_to_string` did.
    Counting up to the bad byte would invent a hunk length for a binary. An
    untracked binary is no source change either: listed, it inflated every
    changed-file count with local databases nobody meant to commit (#423)."""
    repo = repo_with_untracked({"blob.dat": bytes([0, 159, 146, 150, 0, 1, 2])})
    changed = _changed_files(repo.path)

    assert "blob.dat" not in changed
    from diffctx._native.pipeline import build_diff_context

    result = build_diff_context(repo.path, "HEAD", budget_tokens=8000)
    assert not [f for f in result["fragments"] if f["path"].endswith("blob.dat")], "a binary untracked file contributed fragments"


def test_an_untracked_file_past_the_size_cap_is_listed_and_contributes_no_fragments(repo_with_untracked):
    """`max_changed_file_size` is 5 MB and applies downstream, so the file is
    still counted by the untracked scan and listed as changed, yet renders no
    fragment. Sized just past the cap."""
    big = "filler line of text\n" * 400_000
    repo = repo_with_untracked({"huge.log": big})

    from diffctx._native.pipeline import build_diff_context

    result = build_diff_context(repo.path, "HEAD", budget_tokens=8000)

    assert "huge.log" in set(result.get("inventory", {}).get("changed", {}).get("items") or [])
    assert not [f for f in result["fragments"] if f["path"].endswith("huge.log")], (
        "a file past max_changed_file_size contributed fragments"
    )


@pytest.mark.parametrize(("name", "listed"), [("generated.py", True), ("data.db", False)])
def test_a_file_past_the_read_cap_is_a_change_unless_it_is_binary(tmp_path: Path, name: str, listed: bool) -> None:
    """Dropped with the binaries, it left "the working tree matches HEAD" over a
    tree whose one change was a new source file."""
    repo = _history_with_untracked(tmp_path / "repo", 1)
    (repo.path / "helper.py").unlink()
    (repo.path / name).write_bytes((b"x = 1  # filler\n" if listed else b"SQLite\0") * 2_500_000)
    run = subprocess.run(
        [sys.executable, "-m", "diffctx", str(repo.path), "--diff", "--mode", "impact", "-f", "md"],
        capture_output=True,
        text=True,
    )
    assert ("The working tree matches HEAD" in run.stdout) is not listed, run.stdout
    assert ("over the size cap): generated.py" in run.stdout) is listed, run.stdout


@pytest.mark.skipif(sys.platform == "win32", reason="no getrusage on Windows")
def test_a_huge_untracked_file_is_never_held_in_memory(tmp_path: Path) -> None:
    """The peak of a run of its own, against the same run without the file."""
    repo = _history_with_untracked(tmp_path / "repo", 1)
    run = (
        "import resource, sys\n"
        "from diffctx._native.pipeline import build_diff_context\n"
        "build_diff_context(sys.argv[1], 'HEAD', budget_tokens=8000)\n"
        "print(resource.getrusage(resource.RUSAGE_SELF).ru_maxrss * (1 if sys.platform == 'darwin' else 1024))\n"
    )

    def peak() -> int:
        out = subprocess.run([sys.executable, "-c", run, str(repo.path)], check=True, capture_output=True, text=True)
        return int(out.stdout)

    without = peak()
    size = 512 * 2**20
    with (repo.path / "huge.log").open("wb") as huge:
        huge.truncate(size)
    assert peak() < without + size // 4
