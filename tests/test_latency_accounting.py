"""The latency block names every phase of the run (#183).

A phase that is not reported disappears silently: a 182s run reported 5.3s of
phases and nothing said where the rest went. The values are never asserted
against a clock: the engine derives `total_ms` as the sum of the phases, so a
residual bound could not go red for a stage outside the instrumentation, and a
`> 0` on a timer is a fact about the machine's speed.
"""

from __future__ import annotations

import sys

import pytest

from tests.framework.pygit2_backend import Pygit2Repo

# Every phase that is expected to partition the run. `scoring_selection_ms` and
# `total_ms` are aggregates, not phases, so they are excluded from the sum.
PHASE_KEYS = [
    "pre_phase_ms",
    "parse_changed_ms",
    "universe_walk_ms",
    "discovery_ms",
    "parse_discovered_ms",
    "tokenization_ms",
    "graph_build_ms",
    "scoring_ms",
    "selection_ms",
]


@pytest.fixture
def latency_repo(tmp_path):
    repo = Pygit2Repo(tmp_path / "latency_repo")
    repo.add_file("src/calc.py", "def add(a, b):\n    return a + b\n")
    repo.add_file("src/main.py", "from calc import add\n\n\ndef run():\n    return add(1, 2)\n")
    repo.commit("initial")
    repo.add_file("src/calc.py", "def add(a, b):\n    return a + b\n\n\ndef sub(a, b):\n    return a - b\n")
    repo.commit("add sub")
    return repo


def _latency(repo_path):
    from diffctx._native.pipeline import build_diff_context

    result = build_diff_context(repo_path, "HEAD~1..HEAD", budget_tokens=8000)
    latency = result.get("latency")
    assert latency is not None, "the pipeline reported no latency block at all"
    return latency


def test_every_phase_key_is_reported(latency_repo):
    latency = _latency(latency_repo.path)
    missing = [k for k in PHASE_KEYS if k not in latency]
    assert not missing, f"phases missing from the latency block: {missing}"
    assert all(isinstance(latency[k], int | float) and latency[k] >= 0 for k in [*PHASE_KEYS, "total_ms"]), latency


@pytest.mark.skipif(sys.platform == "win32", reason="peak RSS is read with getrusage, which Windows does not have")
def test_peak_rss_is_a_plausible_byte_count(latency_repo):
    peak = _latency(latency_repo.path)["peak_rss_bytes"]
    assert 1 << 20 < peak < 64 << 30, peak
