"""The answer gates refuse a native build: they measure the installed package's entry point."""

from __future__ import annotations

import stat
import sys
from pathlib import Path

import pytest

import measure
import selftest
from installed import require_installed_package


def executable(path: Path, content: bytes) -> Path:
    path.write_bytes(content)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return path


def test_a_console_script_of_a_python_environment_passes(tmp_path):
    script = executable(tmp_path / "diffctx", f"#!{sys.executable}\nimport sys\n".encode())
    assert require_installed_package(script) == script


@pytest.mark.parametrize("content", [b"\x7fELF\x02\x01\x01", b"\xcf\xfa\xed\xfe\x07\x00", b"#!/bin/sh\nexit 0\n"])
def test_a_native_build_or_a_shell_stub_is_refused(tmp_path, content):
    with pytest.raises(SystemExit, match="installed package"):
        require_installed_package(executable(tmp_path / "diffctx", content))


def test_the_oracle_and_its_selftest_take_the_same_refusal(tmp_path, monkeypatch):
    native = executable(tmp_path / "diffctx", b"\x7fELF\x02\x01\x01")
    monkeypatch.setenv("DIFFCTX_BIN", str(native))
    with pytest.raises(SystemExit, match="installed package"):
        measure.diffctx_binary()
    with pytest.raises(SystemExit, match="installed package"):
        selftest.main(["--bin", str(native)])
