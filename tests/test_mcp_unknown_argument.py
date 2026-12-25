from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

import diffctx

pytest.importorskip("mcp", reason="mcp package not installed")


def _git(repo: Path, *args: str) -> None:
    identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"]
    subprocess.run(["git", *identity, "-C", str(repo), *args], check=True, capture_output=True)


def test_an_argument_the_tool_does_not_declare_is_refused(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    repo.mkdir()
    _git(repo, "init", "-q", "-b", "main")
    for body in ("def total(x):\n    return x\n", "def total(x):\n    return x + 1\n"):
        (repo / "a.py").write_text(body)
        _git(repo, "add", "a.py")
        _git(repo, "commit", "-qm", "c")
    env = {
        **os.environ,
        "PYTHONPATH": str(Path(diffctx.__file__).parents[1]),
        "DIFFCTX_CACHE_DIR": str(tmp_path / "cache"),
    }
    server = subprocess.Popen(
        [sys.executable, "-m", "diffctx.mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env
    )

    def send(message: dict) -> None:
        assert server.stdin is not None
        server.stdin.write(json.dumps({"jsonrpc": "2.0", **message}).encode() + b"\n")
        server.stdin.flush()

    def ask(method: str, params: dict) -> dict:
        assert server.stdout is not None
        send({"id": method, "method": method, "params": params})
        while (reply := json.loads(server.stdout.readline())).get("id") != method:
            pass
        return reply["result"]

    def call(**extra: object) -> dict:
        arguments = {"repo_path": str(repo), "diff_ref": "HEAD~1..HEAD", **extra}
        return ask("tools/call", {"name": "diffctx_context", "arguments": arguments})

    try:
        client = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}
        ask("initialize", client)
        send({"method": "notifications/initialized"})
        [tool] = ask("tools/list", {})["tools"]
        declared = call(budget_tokens=4000)
        assert not declared["isError"], declared

        refused = call(budget=4000)
        assert refused["isError"], refused
        assert "'budget' (nearest declared: 'budget_tokens')" in refused["content"][0]["text"]
        assert tool["inputSchema"]["additionalProperties"] is False
    finally:
        server.kill()
        server.wait()
