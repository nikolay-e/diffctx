"""A lost dev dependency must not read as a green run with its tests skipped."""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
WITHOUT_MCP = """
import sys
import pytest
sys.modules["mcp"] = None
sys.exit(pytest.main(["-q", "-n0", "-p", "no:cacheprovider", "tests/test_mcp_fetch_parity.py"]))
"""


@pytest.mark.parametrize(("required", "said"), [("1", "1 error"), ("", "1 skipped")])
def test_a_package_the_full_cell_installs_is_an_error_when_missing_there(required, said):
    env = {**os.environ, "DIFFCTX_REQUIRE_EXTRAS": required}
    run = subprocess.run([sys.executable, "-c", WITHOUT_MCP], cwd=ROOT, env=env, capture_output=True, text=True)
    assert said in run.stdout, run.stdout + run.stderr
