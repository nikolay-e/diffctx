"""Every code in the `Exit codes` list of docs/product/cli.md, asked of both programs.

130 has no row: an interrupt has to arrive while the run is working, which only a clock can time.
The native binary is found as in `test_door_parity`.
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

import pytest

from .conftest import run_diffctx_subprocess
from .test_door_parity import REQUIRE_NATIVE, _git, _native_bin, _write

LAST = ("--diff", "HEAD~1..HEAD")
HEAD = ("--diff", "HEAD")
SYMBOL = ("--symbol", "price")

# case -> (directory, arguments, code)
ROWS = {
    "committed-range": ("repo", LAST, 0),
    "shallow-has-the-revision": ("deep", LAST, 0),
    "absent-diff": ("absent", HEAD, 1),
    "absent-symbol": ("absent", SYMBOL, 1),
    "unknown-flag": ("repo", (*HEAD, "--bogus"), 2),
    "empty-range": ("repo", ("--diff", ""), 2),
    "malformed-duration": ("repo", ("--diff", "1.5h"), 2),
    "malformed-range": ("repo", ("--diff", "HEAD..--x"), 2),
    "unknown-revision": ("repo", ("--diff", "nope"), 2),
    "unknown-side-of-a-range": ("repo", ("--diff", "nope..HEAD"), 2),
    "past-the-first-commit": ("repo", ("--diff", "HEAD~9..HEAD"), 2),
    "not-a-repository": ("plain", HEAD, 3),
    "no-commits-bare-flag": ("unborn", ("--diff",), 3),
    "no-commits-head": ("unborn", HEAD, 3),
    "no-commits-range": ("unborn", LAST, 3),
    "no-commits-staged": ("first", ("--diff", "staged"), 0),
    "no-commits-nothing-staged": ("unborn", ("--diff", "staged"), 4),
    "no-commits-duration": ("unborn", ("--diff", "24h"), 3),
    "no-commits-symbol": ("unborn", SYMBOL, 3),
    "shallow-lacks-the-range": ("shallow", LAST, 3),
    "shallow-lacks-the-revision": ("shallow", ("--diff", "HEAD~1"), 3),
    "shallow-unknown-side": ("shallow", ("--diff", "nope..HEAD"), 3),
    "clean-tree": ("repo", HEAD, 4),
    "shallow-clean-tree": ("shallow", HEAD, 4),
}
DOORS = ["native", "wheel"]


@pytest.fixture(scope="module")
def places(tmp_path_factory) -> Path:
    """`unborn`: no commit; `first`: no commit yet, one file staged; `repo`: three commits, clean; `shallow` and `deep`: its
    clones of one and two commits; `plain`: no repository; `absent` is never made."""
    root = tmp_path_factory.mktemp("exits")
    for name in ("unborn", "first", "repo", "plain"):
        (root / name).mkdir()
    for name in ("unborn", "first", "repo"):
        _git(root / name, "init", "-q", "-b", "main", ".")
        _git(root / name, "config", "user.email", "test@example.com")
        _git(root / name, "config", "user.name", "exit codes")
    _write(root / "first", "price.py", "def price(x):\n    return x\n")
    _git(root / "first", "add", "-A")
    for factor in (1, 2, 3):
        _write(root / "repo", "price.py", f"def price(x):\n    return x * {factor}\n")
        _git(root / "repo", "add", "-A")
        _git(root / "repo", "commit", "-q", "-m", "price")
    for clone, depth in (("shallow", "1"), ("deep", "2")):
        _git(root, "clone", "-q", "--no-local", "--depth", depth, "repo", clone)
    return root


def _exits(door: str, cwd: Path, args: list[str], env: dict[str, str] | None = None, stdout: int = subprocess.PIPE):
    streams = {"stdout": stdout, "stderr": subprocess.PIPE}
    if door == "wheel":
        return run_diffctx_subprocess(args, cwd=cwd, env=env or {}, capture_output=False, **streams)
    binary = _native_bin()
    if binary is None:
        message = "no native binary: set DIFFCTX_NATIVE_BIN"
        if REQUIRE_NATIVE:
            pytest.fail(message)
        pytest.skip(message)
    return subprocess.run([binary, *args], cwd=cwd, env={**os.environ, **(env or {})}, text=True, encoding="utf-8", **streams)


@pytest.mark.parametrize("door", DOORS)
@pytest.mark.parametrize("case", ROWS)
def test_a_run_ends_with_the_documented_code(places, door, case):
    directory, args, code = ROWS[case]
    result = _exits(door, places, [directory, *args, "-q"])
    assert result.returncode == code, result.stderr


@pytest.mark.parametrize("door", DOORS)
def test_a_run_that_did_not_stop_exits_124(places, door):
    result = _exits(door, places, ["repo", *LAST, "-q"], env={"DIFFCTX_TEST_WATCHDOG_GRACE_SECS": "0"})
    assert result.returncode == 124, result.stderr


@pytest.mark.skipif(sys.platform == "win32", reason="exit 141 is SIGPIPE; Windows has no such signal")
@pytest.mark.parametrize("door", DOORS)
def test_a_closed_pipe_exits_141(places, door):
    reader, writer = os.pipe()
    os.close(reader)
    try:
        result = _exits(door, places, ["repo", *LAST, "-q"], stdout=writer)
    finally:
        os.close(writer)
    assert result.returncode == 141, result.stderr
