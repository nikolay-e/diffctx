from __future__ import annotations

import os
import stat
import sys
import threading

import pytest

from tests.conftest import run_diffctx_subprocess

pytestmark = pytest.mark.skipif(sys.platform == "win32", reason="devices, FIFOs and directory modes are POSIX")

_ARGS = [".", "-f", "yaml"]


@pytest.fixture
def read_only_dir(tmp_path):
    directory = tmp_path / "read_only"
    directory.mkdir()
    yield directory
    directory.chmod(stat.S_IRWXU)


def _artifact(project) -> str:
    result = run_diffctx_subprocess([*_ARGS, "-o", "-"], cwd=project)
    assert result.returncode == 0, result.stderr
    return result.stdout


def _lock(directory) -> None:
    directory.chmod(stat.S_IRUSR | stat.S_IXUSR)
    if os.access(directory, os.W_OK):
        pytest.skip("the directory stays writable for this user (root)")


def test_output_to_dev_null_exits_zero(temp_project):
    result = run_diffctx_subprocess([*_ARGS, "-o", os.devnull], cwd=temp_project)

    assert result.returncode == 0, result.stderr
    assert "Traceback" not in result.stderr


def test_output_to_a_fifo_delivers_the_whole_answer(temp_project, tmp_path):
    fifo = tmp_path / "answer.fifo"
    os.mkfifo(fifo)
    received: list[bytes] = []

    def drain() -> None:
        with open(fifo, "rb") as reader:
            received.append(reader.read())

    reader = threading.Thread(target=drain, daemon=True)
    reader.start()
    result = run_diffctx_subprocess([*_ARGS, "-o", str(fifo)], cwd=temp_project, timeout=60)
    reader.join(timeout=30)

    assert result.returncode == 0, result.stderr
    assert not reader.is_alive(), "the FIFO was replaced by a file instead of being written"
    assert received[0].decode("utf-8") == _artifact(temp_project)


def test_output_to_a_file_in_a_read_only_directory_overwrites_it_in_place(temp_project, read_only_dir):
    target = read_only_dir / "answer.yaml"
    target.write_text("stale\n", encoding="utf-8")
    _lock(read_only_dir)

    result = run_diffctx_subprocess([*_ARGS, "-o", str(target)], cwd=temp_project)

    assert result.returncode == 0, result.stderr
    assert target.read_text(encoding="utf-8") == _artifact(temp_project)


def test_an_unwritable_target_fails_with_one_error_line_and_no_traceback(temp_project, read_only_dir):
    target = read_only_dir / "answer.yaml"
    _lock(read_only_dir)

    result = run_diffctx_subprocess([*_ARGS, "-o", str(target)], cwd=temp_project)

    assert result.returncode == 1
    assert "Traceback" not in result.stderr
    assert [line for line in result.stderr.splitlines() if line.startswith("diffctx: error:")] == [
        f"diffctx: error: cannot write '{target}': Permission denied"
    ]
    assert not target.exists()
