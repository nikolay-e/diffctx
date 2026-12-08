"""One version on every surface of the installed artifact.

The CLI, the package metadata, the MCP server's `serverInfo`, `diffctx-mcp --version` and the hook's run log come
from the build label of the package under test. SessionStart and the plugin's launchers name the pinned release:
equal to the artifact for a final release, the last stable one while the tree carries a prerelease, and the same
one in every plugin file either way.
"""

from __future__ import annotations

import importlib.metadata
import importlib.util
import json
import os
import re
import subprocess
import sys
from pathlib import Path

import pytest
from packaging.version import Version

from diffctx._diffctx import BUILD_LABEL

PROJECT_ROOT = Path(__file__).resolve().parent.parent
BRIDGE = PROJECT_ROOT / "plugins" / "diffctx" / "scripts" / "diffctx-hook.py"
PLUGIN_SCRIPTS = (
    PROJECT_ROOT / "plugin" / "hooks" / "diffctx-session.sh",
    PROJECT_ROOT / "plugin" / "hooks" / "diffctx-impact.sh",
)
PIN = re.compile(r"diffctx(?:\[mcp\])?==([0-9][^\s\"')]*)")


def _installed(args: list[str], stdin: str = "", env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, "-m", *args],
        input=stdin,
        capture_output=True,
        text=True,
        encoding="utf-8",
        env={**os.environ, **(env or {})},
        timeout=120,
        check=False,
    )


def _bridge_pins() -> list[str]:
    spec = importlib.util.spec_from_file_location("diffctx_hook_bridge", BRIDGE)
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return PIN.findall(module.SPEC + " " + module.SESSION_MESSAGE)


def test_the_cli_and_the_mcp_launcher_print_the_build_label():
    assert _installed(["diffctx", "--version"]).stdout.split() == ["diffctx", BUILD_LABEL]
    assert _installed(["diffctx.mcp", "--version"]).stdout.split() == ["diffctx-mcp", BUILD_LABEL]


def test_the_package_metadata_is_the_build_label():
    assert Version(importlib.metadata.version("diffctx")) == Version(BUILD_LABEL.removesuffix("+source"))


def test_the_mcp_server_reports_the_build_label():
    pytest.importorskip("mcp")
    handshake = [
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "one-version", "version": "1"},
            },
        },
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
    ]
    done = _installed(["diffctx.mcp"], "".join(json.dumps(message) + "\n" for message in handshake))
    replies = [json.loads(line) for line in done.stdout.splitlines() if line.startswith("{")]
    initialize = next(reply for reply in replies if reply.get("id") == 1)
    assert initialize["result"]["serverInfo"]["version"] == BUILD_LABEL


def test_the_hook_log_ends_with_the_build_label(tmp_path):
    cache = tmp_path / "cache"
    event = {"hook_event_name": "PostToolUse", "cwd": str(tmp_path), "tool_name": "Bash", "tool_input": {"command": "true"}}
    _installed(["diffctx", "hook", "posttooluse"], json.dumps(event), {"DIFFCTX_CACHE_DIR": str(cache)})
    lines = (cache / "diffctx" / "hook-runs.log").read_text(encoding="utf-8").splitlines()
    assert lines[-1].split()[-1] == BUILD_LABEL


def test_every_plugin_file_pins_one_release():
    found = {str(path.relative_to(PROJECT_ROOT)): set(PIN.findall(path.read_text(encoding="utf-8"))) for path in PLUGIN_SCRIPTS}
    found[str(BRIDGE.relative_to(PROJECT_ROOT))] = set(_bridge_pins())
    pinned = set().union(*found.values())
    assert len(pinned) == 1 and all(len(pins) == 1 for pins in found.values()), found


def test_session_start_names_the_artifact_when_that_is_a_final_release():
    running = BUILD_LABEL.removesuffix("+source")
    pinned = set(_bridge_pins())
    assert len(pinned) == 1
    if "-" in running:
        assert Version(pinned.pop()) < Version(running), "a prerelease is never what SessionStart pins"
    else:
        assert pinned == {running}
