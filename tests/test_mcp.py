from __future__ import annotations

import asyncio
import os
import re
import signal
import subprocess
import sys
import threading
from pathlib import Path

import pytest

mcp = pytest.importorskip("mcp", reason="mcp package not installed")
from mcp.server.mcpserver.exceptions import ToolError  # noqa: E402

from tests.framework.pygit2_backend import Pygit2Repo  # noqa: E402
from tests.garbage_data import GARBAGE_FILES  # noqa: E402


@pytest.fixture
def mcp_repo(tmp_path):
    repo = Pygit2Repo(tmp_path / "mcp_test_repo")
    for rel_path, content in GARBAGE_FILES.items():
        repo.add_file(rel_path, content)
    repo.add_file("src/calc.py", "def add(a, b):\n    return a + b\n")
    repo.add_file("src/main.py", "from calc import add\n\ndef run():\n    return add(1, 2)\n")
    repo.commit("initial commit")
    repo.add_file("src/calc.py", "def add(a, b):\n    return a + b\n\ndef subtract(a, b):\n    return a - b\n")
    repo.add_file(
        "src/main.py",
        "from calc import add, subtract\n\ndef run():\n    return add(1, 2)\n\ndef run_sub():\n    return subtract(5, 3)\n",
    )
    repo.commit("add subtract function")
    return repo


_INITIALIZE = (
    b'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18",'
    b'"capabilities":{},"clientInfo":{"name":"t","version":"0"}}}'
)


@pytest.fixture
def server():
    from diffctx.mcp.server import mcp

    return mcp


@pytest.fixture
def legacy_tools(server):
    """The pre-v3 tree-map and glob-read tools, which #127 took off by default.

    Registration is idempotent-by-overwrite on the MCPServer registry, so a class
    that needs them can ask repeatedly. The *default-off* claim is deliberately
    NOT tested through this fixture — a test that registers the tools cannot
    also prove they are absent, so that assertion runs in a fresh process
    (`TestLegacyToolsAreOptIn`).
    """
    from diffctx.mcp.server import register_legacy_tools

    register_legacy_tools(server)


def _get_text(call_result) -> str:
    return call_result.content[0].text


def _run_with_argv(main, argv):
    import sys

    old_argv = sys.argv
    sys.argv = ["diffctx-mcp", *argv]
    try:
        main()
    finally:
        sys.argv = old_argv


class TestMcpMainEntrypoint:
    """Regression (#88): `diffctx-mcp --help` used to produce zero output on
    both stdout and stderr — main() never parsed sys.argv at all before
    falling through to the blocking run_server() call."""

    def test_help_prints_usage_and_exits_zero(self, capsys):
        from diffctx.mcp.__main__ import main

        with pytest.raises(SystemExit) as exc_info:
            _run_with_argv(main, ["--help"])
        assert exc_info.value.code == 0
        captured = capsys.readouterr()
        assert "usage:" in captured.out
        assert captured.err == ""

    def test_unrecognized_argument_errors_cleanly(self, capsys):
        from diffctx.mcp.__main__ import main

        with pytest.raises(SystemExit) as exc_info:
            _run_with_argv(main, ["--bogus"])
        assert exc_info.value.code == 2
        captured = capsys.readouterr()
        assert "unrecognized arguments" in captured.err

    @pytest.mark.skipif(sys.platform == "win32", reason="Popen.send_signal(SIGINT) is POSIX-only")
    def test_an_idle_server_exits_on_sigint(self):
        """gh#932: the stdio reader blocks a worker thread on stdin, which a
        cancelled loop waited for, so an idle server outlived SIGINT until the
        client fell back to SIGTERM or SIGKILL. Stdin stays open here, as a
        client's does; closing it would end the server by EOF instead."""
        import diffctx

        env = {**os.environ, "PYTHONPATH": str(Path(diffctx.__file__).parents[1])}
        server = subprocess.Popen(
            [sys.executable, "-m", "diffctx.mcp"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            env=env,
        )
        try:
            assert server.stdin is not None and server.stdout is not None
            server.stdin.write(_INITIALIZE + b"\n")
            server.stdin.flush()
            assert b'"result"' in server.stdout.readline()
            server.send_signal(signal.SIGINT)
            # A hang guard, not a timing claim: the defect never exits at all.
            assert server.wait(timeout=120) == 0
        finally:
            server.kill()


class TestMcpSubcommand:
    """MCP clients that resolve the executable from the published package name
    run `diffctx`, not `diffctx-mcp`. Without a subcommand that reaches the
    server, they start a tree-mapping run and flood the transport with the
    whole working directory."""

    def test_mcp_subcommand_reaches_the_server(self, monkeypatch):
        from diffctx import cli

        started = []
        monkeypatch.setattr("diffctx.mcp.server.run_server", lambda: started.append(True))
        monkeypatch.setattr(cli.sys, "argv", ["diffctx", "mcp"])
        cli.main()
        assert started, "mcp subcommand did not dispatch to the server"

    def test_bare_invocation_still_maps_the_tree(self, monkeypatch, tmp_path):
        from diffctx import cli

        ran = []
        monkeypatch.setattr("diffctx._app.run", lambda: ran.append(True))
        monkeypatch.setattr(cli.sys, "argv", ["diffctx", str(tmp_path)])
        cli.main()
        assert ran, "non-mcp invocation must still reach the tree/diff pipeline"


_MCP_SPELLING_ARGV = {
    "--diff-ref": [".", "{}", "HEAD~1..HEAD"],
    "--budget-tokens": [".", "--diff", "{}", "4000"],
    "--include-raw-diff": [".", "--diff", "{}"],
    "--include-overflow": [".", "--diff", "--mode", "locate", "{}"],
    "--clipboard": [".", "--diff", "{}"],
}


# MCP arguments the CLI spells as positionals, or that only an MCP reply has.
_MCP_ONLY_ARGUMENTS = frozenset({"repo_path", "paths", "fragment_ids", "max_tokens"})


class TestMcpArgumentsAreCliSpellings:
    """fj#184: agents type the MCP schema's argument names as CLI flags, so
    every argument the tool publishes parses on the CLI to the same request as
    the flag the help names, or is one the CLI spells otherwise."""

    @pytest.mark.asyncio
    async def test_every_published_argument_has_a_cli_spelling(self, server):
        from diffctx.cli import _MCP_SPELLINGS, _build_main_parser

        tool = next(t for t in await server.list_tools() if t.name == "diffctx_context")
        flags = set(_build_main_parser()._option_string_actions)
        unspelled = {
            name
            for name in tool.input_schema["properties"]
            if name not in _MCP_ONLY_ARGUMENTS and f"--{name.replace('_', '-')}" not in flags | set(_MCP_SPELLINGS)
        }
        assert unspelled == set()
        assert set(_MCP_SPELLING_ARGV) == set(_MCP_SPELLINGS)

    @pytest.mark.parametrize("spelling", sorted(_MCP_SPELLING_ARGV))
    def test_an_mcp_spelling_parses_to_the_flag_it_names(self, spelling, tmp_path, monkeypatch):
        from diffctx.cli import _MCP_SPELLINGS, parse_args

        monkeypatch.chdir(tmp_path)
        template = _MCP_SPELLING_ARGV[spelling]
        mcp_spelled = parse_args([token.format(spelling) for token in template])
        cli_spelled = parse_args([token.format(_MCP_SPELLINGS[spelling]) for token in template])
        assert mcp_spelled == cli_spelled

    def test_an_mcp_spelling_takes_its_value_after_an_equals_sign(self, tmp_path, monkeypatch):
        from diffctx.cli import parse_args

        monkeypatch.chdir(tmp_path)
        assert parse_args([".", "--diff-ref=HEAD~1..HEAD"]) == parse_args([".", "--diff=HEAD~1..HEAD"])


class TestServerIdentity:
    """The `initialize` response is how a client learns which diffctx it is
    talking to. An unset version makes
    the SDK report its own — clients saw the mcp package version instead."""

    def test_reports_package_version_not_sdk_version(self, server):
        from diffctx._diffctx import BUILD_LABEL

        assert server.version == BUILD_LABEL

    @pytest.mark.asyncio
    async def test_every_tool_is_annotated_read_only(self, server):
        """MCP defaults are pessimistic: an unannotated tool is advertised as
        destructive and open-world, which costs it auto-permission in clients.
        Every diffctx tool only reads."""
        tools = await server.list_tools()
        assert tools
        for tool in tools:
            assert tool.annotations is not None, f"{tool.name} has no annotations"
            assert tool.annotations.title, f"{tool.name} has no title"
            assert tool.annotations.read_only_hint is True, f"{tool.name} is not read-only"
            assert tool.annotations.open_world_hint is False, f"{tool.name} is open-world"


class TestGetDiffContext:
    @pytest.mark.asyncio
    async def test_returns_markdown(self, server, mcp_repo):
        result = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "pack"},
        )
        text = _get_text(result)
        assert "```" in text
        assert "calc.py" in text

    @pytest.mark.asyncio
    async def test_returns_nonempty_for_real_diff(self, server, mcp_repo):
        result = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "pack"},
        )
        text = _get_text(result)
        assert len(text) > 100
        assert "```" in text

    @pytest.mark.asyncio
    async def test_budget_is_respected(self, server, mcp_repo):
        result_small = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "budget_tokens": 200},
        )
        result_large = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "budget_tokens": 8000},
        )
        assert len(_get_text(result_small)) <= len(_get_text(result_large))

    @pytest.mark.asyncio
    async def test_include_raw_diff_embeds_patch_ahead_of_fragments(self, server, mcp_repo):
        result = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "pack", "include_raw_diff": True},
        )
        text = _get_text(result)
        assert "## Raw diff" in text
        assert "+def subtract(a, b):" in text
        assert text.index("## Raw diff") < text.index("## `")

    @pytest.mark.asyncio
    async def test_raw_diff_is_additive_selection_unchanged(self, server, mcp_repo):
        args = {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "pack"}
        without = _get_text(await server.call_tool("diffctx_context", args))
        with_raw = _get_text(await server.call_tool("diffctx_context", {**args, "include_raw_diff": True}))
        assert "## Raw diff" not in without
        raw_start = with_raw.index("## Raw diff")
        fragments_after_raw = with_raw[with_raw.index("\n## ", raw_start + 1) :]
        assert fragments_after_raw in without

    @pytest.mark.asyncio
    async def test_locate_mode_returns_versioned_navigation_json(self, server, mcp_repo):
        import json

        result = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "locate"},
        )
        doc = json.loads(_get_text(result))
        assert doc["schema"] == "diffctx.locate.v2"
        assert doc["items"]
        assert all(i["reasons"] for i in doc["items"])

    @pytest.mark.asyncio
    async def test_default_diff_ref_follows_the_work_in_front_of_the_agent(self, server, mcp_repo):
        import json

        args = {"repo_path": str(mcp_repo.path), "mode": "locate"}
        clean = json.loads(_get_text(await server.call_tool("diffctx_context", args)))
        assert clean["range"]["messages"][0] == "add subtract function"

        (mcp_repo.path / "src" / "extra.py").write_text("from calc import add\n\nX = add(2, 2)\n", encoding="utf-8")
        dirty = json.loads(_get_text(await server.call_tool("diffctx_context", args)))
        assert dirty["inventory"]["changed"]["items"] == ["src/extra.py"]

    @pytest.mark.asyncio
    async def test_head_means_the_uncommitted_work_and_says_where_the_last_commit_is(self, server, mcp_repo):
        """#368: `diff_ref="HEAD"` on a clean tree read as "this commit reaches
        nothing", while the commit itself changed 40 files. HEAD is the working
        tree everywhere (CLI, hook, skill); the answer and the surface say how to
        ask for the last commit instead."""
        clean = _get_text(await server.call_tool("diffctx_context", {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD"}))
        assert "uncommitted changes: 0 changed file(s)" in clean
        assert "HEAD~1..HEAD" in clean
        last = _get_text(await server.call_tool("diffctx_context", {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD"}))
        assert "HEAD~1..HEAD: 2 changed file(s)" in last
        tool = next(t for t in await server.list_tools() if t.name == "diffctx_context")
        assert "HEAD~1..HEAD" in (tool.description or "")

    @pytest.mark.asyncio
    async def test_a_single_commit_clean_tree_defaults_to_the_working_tree(self, server, tmp_path):
        # The clean-tree default is HEAD~1..HEAD, which a first commit cannot
        # resolve; the answer is the (empty) working tree, not an error that
        # names a range the caller never passed.
        import json

        repo = Pygit2Repo(tmp_path / "first")
        repo.add_file("one.py", "x = 1\n")
        repo.commit("first")
        doc = json.loads(_get_text(await server.call_tool("diffctx_context", {"repo_path": str(repo.path), "mode": "locate"})))
        assert doc["schema"] == "diffctx.locate.v2"
        assert doc.get("inventory", {}).get("changed", {}).get("items", []) == []

    @pytest.mark.asyncio
    async def test_locate_counts_the_overflow_and_lists_it_only_on_request(self, server, mcp_repo):
        import json

        from diffctx._native import build_locate

        engine = json.loads(build_locate(root_dir=mcp_repo.path, diff_range="HEAD~1..HEAD", budget_tokens=40, timeout=60))
        assert engine["overflow"]["total"], "the fixture must overflow for this test to mean anything"

        args = {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "locate", "budget_tokens": 40}
        doc = json.loads(_get_text(await server.call_tool("diffctx_context", args)))
        assert not doc["overflow"].get("items")
        assert doc["overflow"]["total"] == engine["overflow"]["total"]

        asked = json.loads(_get_text(await server.call_tool("diffctx_context", {**args, "include_overflow": True})))
        assert asked["overflow"]["total"] >= len(asked["overflow"].get("items", []))

    @pytest.mark.asyncio
    async def test_include_overflow_is_refused_outside_locate(self, server, mcp_repo):
        args = {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "include_overflow": True}
        with pytest.raises(ToolError, match="locate"):
            await server.call_tool("diffctx_context", args)

    @pytest.mark.asyncio
    async def test_locate_rejects_include_raw_diff(self, server, mcp_repo):
        args = {
            "repo_path": str(mcp_repo.path),
            "diff_ref": "HEAD~1..HEAD",
            "mode": "locate",
            "include_raw_diff": True,
        }
        with pytest.raises(ToolError, match="pack"):
            await server.call_tool("diffctx_context", args)

    @pytest.mark.asyncio
    async def test_locate_clipboard_degrades_to_inline_json(self, server, mcp_repo, monkeypatch):
        monkeypatch.setattr("diffctx.clipboard.detect_clipboard_command", lambda: None)
        result = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "locate", "clipboard": True},
        )
        text = _get_text(result)
        assert "clipboard unavailable" in text
        assert '"diffctx.locate.v2"' in text

    @pytest.mark.asyncio
    async def test_locate_respects_max_tokens_cap(self, server, mcp_repo):
        result = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "locate", "max_tokens": 1},
        )
        text = _get_text(result)
        assert "exceeding max_tokens" in text
        assert "diffctx.locate.v2" not in text

    @pytest.mark.asyncio
    async def test_invalid_mode_is_rejected(self, server, mcp_repo):
        args = {"repo_path": str(mcp_repo.path), "mode": "navigate"}
        with pytest.raises(ToolError, match="mode"):
            await server.call_tool("diffctx_context", args)

    @pytest.mark.asyncio
    async def test_invalid_repo_path(self, server, tmp_path):
        args = {"repo_path": str(tmp_path / "nonexistent"), "diff_ref": "HEAD~1..HEAD"}
        with pytest.raises(ToolError, match="Not a directory"):
            await server.call_tool("diffctx_context", args)

    @pytest.mark.asyncio
    async def test_not_a_git_repo(self, server, tmp_path):
        plain_dir = tmp_path / "not_a_repo"
        plain_dir.mkdir()
        args = {"repo_path": str(plain_dir), "diff_ref": "HEAD~1..HEAD"}
        with pytest.raises(ToolError, match="Not a git repository"):
            await server.call_tool("diffctx_context", args)

    @pytest.mark.asyncio
    async def test_allowed_paths_enforcement(self, server, mcp_repo, monkeypatch):
        monkeypatch.setenv("DIFFCTX_ALLOWED_PATHS", "/some/other/path")
        args = {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD"}
        with pytest.raises(ToolError, match="outside the roots this server is allowed to read"):
            await server.call_tool("diffctx_context", args)

    @pytest.mark.asyncio
    async def test_invalid_diff_range(self, server, mcp_repo):
        args = {"repo_path": str(mcp_repo.path), "diff_ref": "nonexistent_ref..HEAD"}
        with pytest.raises(ToolError):
            await server.call_tool("diffctx_context", args)


class TestGetTreeMap:
    pytestmark = pytest.mark.usefixtures("legacy_tools")

    @pytest.mark.asyncio
    async def test_returns_tree_for_repo(self, server, mcp_repo):
        result = await server.call_tool(
            "get_tree_map",
            {"repo_path": str(mcp_repo.path)},
        )
        text = _get_text(result)
        assert "calc.py" in text
        assert "main.py" in text

    @pytest.mark.asyncio
    async def test_subdirectory_scopes_output(self, server, mcp_repo):
        result = await server.call_tool(
            "get_tree_map",
            {"repo_path": str(mcp_repo.path), "subdirectory": "src"},
        )
        text = _get_text(result)
        assert "calc.py" in text

    @pytest.mark.asyncio
    async def test_no_content_omits_file_bodies(self, server, mcp_repo):
        result = await server.call_tool(
            "get_tree_map",
            {"repo_path": str(mcp_repo.path), "no_content": True},
        )
        text = _get_text(result)
        assert "calc.py" in text
        assert "def add" not in text

    @pytest.mark.asyncio
    async def test_unknown_output_format_falls_back_to_yaml(self, server, mcp_repo):
        result = await server.call_tool(
            "get_tree_map",
            {"repo_path": str(mcp_repo.path), "output_format": "not_a_format"},
        )
        text = _get_text(result)
        assert "calc.py" in text
        assert "name:" in text or "type:" in text


class TestGetFileContext:
    pytestmark = pytest.mark.usefixtures("legacy_tools")

    @pytest.mark.asyncio
    async def test_glob_returns_matched_file_contents(self, server, mcp_repo):
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(mcp_repo.path), "patterns": ["src/*.py"]},
        )
        text = _get_text(result)
        assert "calc.py" in text
        assert "def add" in text

    @pytest.mark.asyncio
    async def test_dry_run_lists_without_reading(self, server, mcp_repo):
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(mcp_repo.path), "patterns": ["src/*.py"], "dry_run": True},
        )
        text = _get_text(result)
        assert "Would match" in text
        assert "def add" not in text

    @pytest.mark.asyncio
    async def test_no_match_returns_explicit_message(self, server, mcp_repo):
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(mcp_repo.path), "patterns": ["nonexistent_*.xyz"]},
        )
        text = _get_text(result)
        assert "No files matched" in text


class TestPathTraversalContainment:
    pytestmark = pytest.mark.usefixtures("legacy_tools")

    @pytest.mark.asyncio
    async def test_get_file_context_glob_traversal_returns_only_contained_paths(self, server, mcp_repo):
        outside_secret = mcp_repo.path.parent / "secret.txt"
        outside_secret.write_text("SHOULD_NOT_LEAK\n")
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(mcp_repo.path), "patterns": ["../secret.txt"]},
        )
        text = _get_text(result)
        assert "SHOULD_NOT_LEAK" not in text, "glob traversal escaped repo_path; M2 regression"

    @pytest.mark.asyncio
    async def test_get_tree_map_subdirectory_traversal_rejected(self, server, mcp_repo):
        args = {"repo_path": str(mcp_repo.path), "subdirectory": "../"}
        with pytest.raises((ToolError, ValueError), match=r"escapes|outside|not.*directory"):
            await server.call_tool("get_tree_map", args)


class TestToolDeadline:
    pytestmark = pytest.mark.usefixtures("legacy_tools")
    """The engine caps each git subprocess but not the CPU-bound phases, and
    the MCP path has no CLI watchdog behind it — without a deadline in the tool
    itself one call wedges the server for the lifetime of the client."""

    @pytest.mark.asyncio
    async def test_tool_call_fails_when_the_deadline_passes(self, server, mcp_repo, monkeypatch):
        from diffctx.mcp import server as server_module

        monkeypatch.setattr(server_module, "_DEFAULT_TIMEOUT_SECONDS", 0)
        args = {"repo_path": str(mcp_repo.path)}
        with pytest.raises(ToolError, match="exceeded the 0s deadline"):
            await server.call_tool("get_tree_map", args)

    @pytest.mark.asyncio
    async def test_every_tool_warns_that_repo_content_is_untrusted(self, server):
        tools = await server.list_tools()
        assert tools
        for tool in tools:
            assert "untrusted" in (tool.description or ""), f"{tool.name} omits the untrusted-content warning"


class TestSymlinkJail:
    pytestmark = pytest.mark.usefixtures("legacy_tools")
    """The allow-list is only a jail if containment is decided on the real path:
    a symlink sitting inside an allowed directory otherwise hands the server
    read access to whatever it points at."""

    @pytest.mark.asyncio
    async def test_repo_path_symlink_out_of_allowed_dir_is_rejected(self, server, tmp_path, monkeypatch):
        allowed = tmp_path / "allowed"
        allowed.mkdir()
        outside = Pygit2Repo(tmp_path / "outside_repo")
        outside.add_file("src/calc.py", "def add(a, b):\n    return a + b\n")
        outside.commit("initial commit")
        link = allowed / "repo_link"
        link.symlink_to(outside.path, target_is_directory=True)

        monkeypatch.setenv("DIFFCTX_ALLOWED_PATHS", str(allowed))
        args = {"repo_path": str(link), "diff_ref": "HEAD"}
        with pytest.raises(ToolError, match="outside the roots this server is allowed to read") as exc:
            await server.call_tool("diffctx_context", args)
        # A refusal must not name the link's TARGET: resolving the symlink is how
        # the check works, and echoing the result would tell a caller that was
        # just denied exactly what lies outside its jail (#147).
        #
        # Echoing the caller's own `repo_path` back is not disclosure — it is the
        # argument they sent — and the distinction is pinned here so a later pass
        # at "no absolute paths in errors" does not strip the one part of the
        # message that says which input was refused.
        message = str(exc.value)
        assert str(outside.path) not in message
        assert str(link) in message

    @pytest.mark.asyncio
    async def test_get_file_context_does_not_follow_symlink_out_of_repo(self, server, mcp_repo):
        outside_secret = mcp_repo.path.parent / "outside_secret.txt"
        outside_secret.write_text("SHOULD_NOT_LEAK\n")
        (mcp_repo.path / "innocent.txt").symlink_to(outside_secret)

        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(mcp_repo.path), "patterns": ["*.txt"]},
        )
        assert "SHOULD_NOT_LEAK" not in _get_text(result)

    @pytest.mark.asyncio
    async def test_get_tree_map_subdirectory_symlink_out_of_repo_is_rejected(self, server, mcp_repo, tmp_path):
        outside_dir = tmp_path / "outside_dir"
        outside_dir.mkdir()
        (outside_dir / "secret.txt").write_text("SHOULD_NOT_LEAK\n")
        (mcp_repo.path / "escape").symlink_to(outside_dir, target_is_directory=True)

        args = {"repo_path": str(mcp_repo.path), "subdirectory": "escape"}
        with pytest.raises(ToolError, match="escapes repo_path"):
            await server.call_tool("get_tree_map", args)


class TestBudgetTokensValidation:
    """budget_tokens is the only diffctx_context parameter with no guard: a
    negative value below the -1 unlimited sentinel used to sail straight
    into the native pipeline, and 0 (a legitimate strict-zero floor) had no
    documented meaning at this surface."""

    @pytest.mark.asyncio
    async def test_value_below_unlimited_sentinel_is_rejected(self, server, mcp_repo):
        args = {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "budget_tokens": -2}
        with pytest.raises(ToolError, match=r"budget_tokens must be >= -1"):
            await server.call_tool("diffctx_context", args)

    @pytest.mark.asyncio
    async def test_strict_zero_floor_is_accepted(self, server, mcp_repo):
        result = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "budget_tokens": 0},
        )
        assert isinstance(_get_text(result), str)

    @pytest.mark.parametrize("tool", ["diffctx_context", "get_tree_map", "get_file_context"])
    @pytest.mark.parametrize("max_tokens", [0, -5])
    @pytest.mark.asyncio
    async def test_a_max_tokens_below_one_is_refused(self, server, mcp_repo, legacy_tools, tool, max_tokens):
        args = {"repo_path": str(mcp_repo.path), "patterns": ["src/*.py"], "max_tokens": max_tokens}
        with pytest.raises(ToolError, match="max_tokens must be >= 1"):
            await server.call_tool(tool, args)

    @pytest.mark.asyncio
    async def test_a_response_exactly_at_max_tokens_is_returned_uncapped(self, server, mcp_repo):
        from diffctx._diffctx import count_tokens

        args = {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD"}
        full = _get_text(await server.call_tool("diffctx_context", args))
        n = count_tokens(full)
        exact = _get_text(await server.call_tool("diffctx_context", {**args, "max_tokens": n, "budget_tokens": n}))
        assert exact == full

    @pytest.mark.asyncio
    async def test_a_budget_above_max_tokens_is_fitted_to_it_and_said(self, server, mcp_repo):
        """#645: budget_tokens=30000 under max_tokens=25000 was fitted to 30000
        and then refused whole, or overflowed the client; it is fitted to the
        cap, and the reply says the budget was lowered."""
        from diffctx._diffctx import count_tokens

        args = {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "pack"}
        full = _get_text(await server.call_tool("diffctx_context", args))
        cap = count_tokens(full) - 1
        fitted = _get_text(await server.call_tool("diffctx_context", {**args, "max_tokens": cap, "budget_tokens": cap * 4}))
        assert fitted.startswith(f"Note: budget_tokens={cap * 4:,} is above max_tokens={cap:,}"), fitted
        assert "exceeding max_tokens" not in fitted, fitted
        assert count_tokens(fitted) <= cap, fitted

    @pytest.mark.asyncio
    async def test_unlimited_budget_is_still_capped_by_max_tokens(self, server, mcp_repo):
        result = await server.call_tool(
            "diffctx_context",
            {
                "repo_path": str(mcp_repo.path),
                "diff_ref": "HEAD~1..HEAD",
                "mode": "locate",
                "budget_tokens": -1,
                "max_tokens": 1,
            },
        )
        text = _get_text(result)
        assert "exceeding max_tokens=1" in text
        assert "Nothing was returned" in text


class TestTokenBudgetGuardExecutes:
    """The over-budget branch on get_tree_map (:214) and get_file_context
    (:324) decides between returning real content and a refusal notice.
    Every other fixture in this suite stays far under the 25k default, so
    the branch was dead code outside these tests.

    The class-level timeout overrides the global 10s: the diff-context legs
    run the full parse+graph+selection pipeline over a 1500-function file at
    an unlimited budget, which fits 10s locally but not on a loaded CI
    runner sharing the box with xdist siblings. 1500 stays under the 2000
    changed definitions a file may hold before it is only named as over the
    size cap (gh#619)."""

    pytestmark = pytest.mark.usefixtures("legacy_tools")

    @pytest.fixture
    def big_file_repo(self, tmp_path):
        repo = Pygit2Repo(tmp_path / "big_file_repo")
        repo.add_file("small.py", "def noop():\n    return None\n")
        repo.commit("initial commit")
        big_content = "\n".join(f"def func_{i}():\n    return {i}  # marker_{i}" for i in range(1500))
        repo.add_file("big.py", big_content)
        repo.commit("add big file")
        return repo

    @pytest.mark.asyncio
    async def test_get_tree_map_over_budget_returns_notice(self, server, big_file_repo):
        result = await server.call_tool(
            "get_tree_map",
            {"repo_path": str(big_file_repo.path), "max_tokens": 100},
        )
        text = _get_text(result)
        assert "exceeding max_tokens=100" in text
        assert "Nothing was returned" in text

    @pytest.mark.asyncio
    async def test_get_tree_map_under_generous_budget_returns_content(self, server, big_file_repo):
        result = await server.call_tool(
            "get_tree_map",
            {"repo_path": str(big_file_repo.path), "max_tokens": 200_000},
        )
        assert "func_0" in _get_text(result)

    @pytest.mark.asyncio
    async def test_get_file_context_over_budget_returns_notice(self, server, big_file_repo):
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(big_file_repo.path), "patterns": ["big.py"], "max_tokens": 100},
        )
        text = _get_text(result)
        assert "exceeding max_tokens=100" in text
        assert "Nothing was returned" in text

    @pytest.mark.asyncio
    async def test_get_file_context_under_generous_budget_returns_content(self, server, big_file_repo):
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(big_file_repo.path), "patterns": ["big.py"], "max_tokens": 200_000},
        )
        assert "func_0" in _get_text(result)

    @pytest.mark.asyncio
    async def test_diffctx_context_over_budget_returns_notice(self, server, big_file_repo):
        result = await server.call_tool(
            "diffctx_context",
            {
                "repo_path": str(big_file_repo.path),
                "diff_ref": "HEAD~1..HEAD",
                "mode": "locate",
                "budget_tokens": -1,
                "max_tokens": 1,
            },
        )
        text = _get_text(result)
        assert "exceeding max_tokens=1" in text

    @pytest.mark.asyncio
    async def test_diffctx_context_under_generous_budget_returns_content(self, server, big_file_repo):
        result = await server.call_tool(
            "diffctx_context",
            {
                "repo_path": str(big_file_repo.path),
                "diff_ref": "HEAD~1..HEAD",
                "mode": "locate",
                "budget_tokens": -1,
                "max_tokens": 200_000,
            },
        )
        assert "func_0" in _get_text(result)


class TestFileContextTruncationAndDedup:
    """With 400 matches the old loop silently stopped at max_files and
    reported '# 50 files matched' with no truncation marker — the agent had
    no way to tell a full read from a partial one. Overlapping glob patterns
    (a natural LLM-authored pair) also burned slots twice for the same
    file."""

    pytestmark = pytest.mark.usefixtures("legacy_tools")

    @pytest.fixture
    def many_files_repo(self, tmp_path):
        repo = Pygit2Repo(tmp_path / "many_files_repo")
        for i in range(60):
            repo.add_file(f"src/mod_{i:03d}.py", f"def fn_{i}():\n    return {i}\n")
        repo.commit("many files")
        return repo

    @pytest.mark.asyncio
    async def test_truncation_beyond_max_files_is_disclosed(self, server, many_files_repo):
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(many_files_repo.path), "patterns": ["src/*.py"], "max_files": 10},
        )
        text = _get_text(result)
        assert "10 files matched" in text
        assert "60 total" in text
        assert "TRUNCATED" in text

    @pytest.mark.asyncio
    async def test_dry_run_truncation_is_disclosed(self, server, many_files_repo):
        result = await server.call_tool(
            "get_file_context",
            {
                "repo_path": str(many_files_repo.path),
                "patterns": ["src/*.py"],
                "max_files": 10,
                "dry_run": True,
            },
        )
        text = _get_text(result)
        assert "Would match 60 files" in text
        assert "TRUNCATED" in text

    @pytest.mark.asyncio
    async def test_no_truncation_when_matches_fit(self, server, mcp_repo):
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(mcp_repo.path), "patterns": ["src/*.py"]},
        )
        assert "TRUNCATED" not in _get_text(result)

    @pytest.mark.parametrize("max_files", [0, -1])
    @pytest.mark.asyncio
    async def test_a_max_files_below_one_is_refused_not_reported_as_no_match(self, server, mcp_repo, max_files):
        args = {"repo_path": str(mcp_repo.path), "patterns": ["src/*.py"], "max_files": max_files}
        with pytest.raises(ToolError, match="max_files must be >= 1"):
            await server.call_tool("get_file_context", args)

    @pytest.mark.asyncio
    async def test_max_files_equal_to_the_match_count_is_not_a_truncation(self, server, mcp_repo):
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(mcp_repo.path), "patterns": ["src/*.py"], "max_files": 2},
        )
        text = _get_text(result)
        assert "2 files matched" in text
        assert "TRUNCATED" not in text

    @pytest.mark.asyncio
    async def test_absolute_pattern_reaching_the_repo_through_a_symlink_is_reported(self, server, mcp_repo, tmp_path):
        """Containment is checked on the resolved path while the report keyed off
        the raw glob match, so a file accepted as inside the repo could still be
        inexpressible relative to it — surfacing as an opaque ValueError instead
        of the file's contents."""
        link = tmp_path / "repo_link"
        link.symlink_to(mcp_repo.path, target_is_directory=True)

        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(mcp_repo.path), "patterns": [str(link / "src" / "calc.py")]},
        )
        text = _get_text(result)
        assert "## src/calc.py" in text
        assert "def add" in text

    @pytest.mark.asyncio
    async def test_overlapping_glob_patterns_do_not_duplicate_files(self, server, mcp_repo):
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(mcp_repo.path), "patterns": ["src/*.py", "src/**/*.py"]},
        )
        text = _get_text(result)
        assert text.count("## src/calc.py") == 1
        assert text.count("## src/main.py") == 1
        assert "2 files matched" in text


class TestClipboardDegradation:
    """copy_to_clipboard raises ClipboardError with no DISPLAY/WAYLAND_DISPLAY
    or pbcopy — the default state of a headless MCP server. The CLI degrades
    to stdout in that case; the MCP tools must not throw away already-computed
    content and raise a bare ToolError instead."""

    pytestmark = pytest.mark.usefixtures("legacy_tools")

    @pytest.mark.asyncio
    async def test_diffctx_context_degrades_instead_of_raising(self, server, mcp_repo, monkeypatch):
        monkeypatch.setattr("diffctx.clipboard.detect_clipboard_command", lambda: None)
        result = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "locate", "clipboard": True},
        )
        text = _get_text(result)
        assert "clipboard unavailable" in text
        assert "calc.py" in text

    @pytest.mark.asyncio
    async def test_get_tree_map_degrades_instead_of_raising(self, server, mcp_repo, monkeypatch):
        monkeypatch.setattr("diffctx.clipboard.detect_clipboard_command", lambda: None)
        result = await server.call_tool(
            "get_tree_map",
            {"repo_path": str(mcp_repo.path), "clipboard": True},
        )
        text = _get_text(result)
        assert "clipboard unavailable" in text
        assert "calc.py" in text

    @pytest.mark.asyncio
    async def test_get_file_context_degrades_instead_of_raising(self, server, mcp_repo, monkeypatch):
        monkeypatch.setattr("diffctx.clipboard.detect_clipboard_command", lambda: None)
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(mcp_repo.path), "patterns": ["src/*.py"], "clipboard": True},
        )
        text = _get_text(result)
        assert "clipboard unavailable" in text
        assert "def add" in text


class TestClipboardCopies:
    # The success path, through a real clipboard command: a tiny script that writes its stdin to a
    # file stands in for pbcopy/clip/xclip, which is the external-tool boundary and the one seam
    # these tests monkeypatch. Every "Copied ..." reply is checked against what actually reached the
    # sink; the fetch reply used to count ids requested, not fragments resolved (T5.3).

    @pytest.fixture
    def sink(self, tmp_path, monkeypatch):
        import sys

        script = tmp_path / "sink.py"
        script.write_text("import sys\nopen(sys.argv[1], 'wb').write(sys.stdin.buffer.read())\n", encoding="utf-8")
        out = tmp_path / "clipboard.txt"
        monkeypatch.setattr("diffctx.clipboard.detect_clipboard_command", lambda: [sys.executable, str(script), str(out)])
        return out

    @staticmethod
    def _pasted(out) -> str:
        import sys

        return out.read_bytes().decode("utf-16le" if sys.platform == "win32" else "utf-8")

    @pytest.mark.asyncio
    async def test_the_fetch_reply_counts_fragments_resolved_not_ids_requested(self, server, mcp_repo, sink):
        args = {
            "repo_path": str(mcp_repo.path),
            "diff_ref": "HEAD~1..HEAD",
            "fragment_ids": ["src/calc.py:1-2", "no/such/file.py:1-2", ":bad"],
        }
        inline = _get_text(await server.call_tool("diffctx_context", args))
        assert "def add(a, b):" in inline
        assert "Not found" in inline
        assert "Unparseable" in inline

        reply = _get_text(await server.call_tool("diffctx_context", {**args, "clipboard": True}))

        assert reply == "Copied 1 of 3 fragments to clipboard"
        assert self._pasted(sink) == inline

    @pytest.mark.asyncio
    async def test_the_locate_reply_counts_the_items_it_copied(self, server, mcp_repo, sink):
        import json

        args = {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "locate"}
        reply = _get_text(await server.call_tool("diffctx_context", {**args, "clipboard": True}))

        pasted = json.loads(self._pasted(sink))
        assert pasted["schema"] == "diffctx.locate.v2"
        assert len(pasted["items"]) > 0
        assert reply == f"Copied locate JSON ({len(pasted['items'])} items) to clipboard"

    @pytest.mark.asyncio
    async def test_the_pack_reply_counts_the_fragments_it_copied(self, server, mcp_repo, sink):
        from diffctx._native import build_diff_context

        args = {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "pack"}
        inline = _get_text(await server.call_tool("diffctx_context", args))
        reply = _get_text(await server.call_tool("diffctx_context", {**args, "clipboard": True}))

        assert self._pasted(sink) == inline
        engine = build_diff_context(root_dir=mcp_repo.path, diff_range="HEAD~1..HEAD", timeout=60)
        assert engine["fragments"]
        assert reply == f"Copied diff context ({len(engine['fragments'])} fragments) to clipboard"


class TestRepoPathWalksUpToRoot:
    """diffctx_context(repo_path='/repo/src') used to fail with 'Not a git
    repository' even though it plainly is inside one. repo_path only locates
    the .git directory (diff_range still addresses the whole repo), so
    walking up to the repo root is safe and turns a dead end into a working
    call. Bare repos and worktree checkouts were rejected the same way even
    at their own root."""

    @staticmethod
    def _run_git(*args, cwd):
        subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True)

    @pytest.mark.asyncio
    async def test_subdirectory_of_a_normal_repo_is_accepted(self, server, mcp_repo):
        result = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path / "src"), "diff_ref": "HEAD~1..HEAD", "mode": "locate"},
        )
        assert "calc.py" in _get_text(result)

    @pytest.mark.asyncio
    async def test_subdirectory_of_a_worktree_checkout_is_accepted(self, server, mcp_repo, tmp_path):
        worktree_path = tmp_path / "wt"
        self._run_git("worktree", "add", str(worktree_path), "-b", "wt-branch", cwd=mcp_repo.path)
        result = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(worktree_path / "src"), "diff_ref": "HEAD~1..HEAD", "mode": "locate"},
        )
        assert "calc.py" in _get_text(result)

    @pytest.mark.asyncio
    async def test_a_bare_clone_is_rejected_because_policy_files_need_a_working_tree(self, server, mcp_repo, tmp_path):
        # `.gitignore` and `.diffctx/ignore` live in the checkout. A bare repository was admitted
        # and served what a worktree clone of the same history withholds, because there was no disk
        # for the rules to be read from (T3.2).
        bare_path = tmp_path / "bare.git"
        self._run_git("clone", "--bare", str(mcp_repo.path), str(bare_path), cwd=tmp_path)
        for target in (bare_path, bare_path / "refs"):
            with pytest.raises(ToolError, match="bare repository") as refused:
                await server.call_tool("diffctx_context", {"repo_path": str(target), "diff_ref": "HEAD~1..HEAD"})
            assert str(target) in str(refused.value)

    @pytest.mark.asyncio
    async def test_a_directory_with_no_git_repo_anywhere_above_it_is_still_rejected(self, server, tmp_path):
        plain_dir = tmp_path / "not_a_repo"
        plain_dir.mkdir()
        args = {"repo_path": str(plain_dir), "diff_ref": "HEAD~1..HEAD"}
        with pytest.raises(ToolError, match="Not a git repository"):
            await server.call_tool("diffctx_context", args)


class TestConcurrencyAndTimeoutRecovery:
    """abandon_on_cancel=True exists so a timed-out call fails fast without
    wedging the server. The only prior timeout test never actually asserted
    that goal — it just checked the error string. These tests exercise the
    stated goal directly: a following call must still succeed, and two real
    calls must be able to run concurrently."""

    pytestmark = pytest.mark.usefixtures("legacy_tools")

    @pytest.mark.asyncio
    async def test_server_stays_responsive_after_a_timed_out_call(self, server, mcp_repo, monkeypatch):
        from diffctx.mcp import server as server_module

        monkeypatch.setattr(server_module, "_DEFAULT_TIMEOUT_SECONDS", 0)
        args = {"repo_path": str(mcp_repo.path)}
        with pytest.raises(ToolError, match="exceeded the 0s deadline"):
            await server.call_tool("get_tree_map", args)

        monkeypatch.setattr(server_module, "_DEFAULT_TIMEOUT_SECONDS", 300)
        result = await server.call_tool("get_tree_map", {"repo_path": str(mcp_repo.path)})
        assert "calc.py" in _get_text(result)

    @pytest.mark.asyncio
    async def test_concurrent_tool_calls_on_a_real_repo_both_succeed(self, server, mcp_repo):
        diff_result, tree_result = await asyncio.gather(
            server.call_tool(
                "diffctx_context",
                {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "locate"},
            ),
            server.call_tool("get_tree_map", {"repo_path": str(mcp_repo.path)}),
        )
        assert "calc.py" in _get_text(diff_result)
        assert "calc.py" in _get_text(tree_result)


class TestGitRefInjection:
    """A diff range reaches a `git` argv. Anything option-shaped must be
    refused before git can interpret it — `--ext-diff`/`--textconv` would
    re-enable repository-configured filter commands that diffctx disables."""

    @pytest.mark.parametrize(
        "diff_range",
        ["--ext-diff", "--textconv", "-p", "--upload-pack=touch /tmp/pwn", "-u"],
    )
    @pytest.mark.asyncio
    async def test_option_shaped_range_is_refused_before_git_sees_it(self, server, mcp_repo, diff_range):
        args = {"repo_path": str(mcp_repo.path), "diff_ref": diff_range}
        with pytest.raises(ToolError, match="invalid diff range:"):
            await server.call_tool("diffctx_context", args)

    @pytest.mark.parametrize("mode", ["locate", "pack"])
    @pytest.mark.asyncio
    async def test_dashes_inside_a_ref_name_still_reach_git(self, server, mcp_repo, mode):
        # The syntax gate rejects a leading dash only; git must still resolve
        # `no-such-branch`, and both modes must answer with the same hint.
        args = {"repo_path": str(mcp_repo.path), "diff_ref": "no-such-branch..HEAD", "mode": mode}
        with pytest.raises(ToolError, match=r"Invalid diff range 'no-such-branch\.\.HEAD'.*git log --oneline"):
            await server.call_tool("diffctx_context", args)

    @pytest.mark.asyncio
    async def test_ordinary_range_is_unaffected(self, server, mcp_repo):
        result = await server.call_tool(
            "diffctx_context",
            {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "locate"},
        )
        assert "calc.py" in _get_text(result)


class TestFileContextHonoursTheIgnoreContract:
    """`get_file_context` accepts `**/*`, so it is the widest read surface the
    MCP server exposes. It used to glob without the ignore specs that
    `get_tree_map` and diff mode both apply, which made `.diffctx/ignore` — a
    security contract — advisory for anyone who asked directly."""

    pytestmark = pytest.mark.usefixtures("legacy_tools")

    @staticmethod
    def _repo(tmp_path):
        root = tmp_path / "ignored_repo"
        (root / ".diffctx").mkdir(parents=True)
        (root / ".diffctx" / "ignore").write_text("secrets/\n*.key\n")
        (root / "secrets").mkdir()
        (root / "secrets" / "prod.env").write_text("API_TOKEN=must-not-surface\n")
        (root / "deploy.key").write_text("PRIVATE-KEY-must-not-surface\n")
        (root / "app.py").write_text("def run():\n    return 1\n")
        return root

    @pytest.mark.asyncio
    async def test_a_declared_exclusion_is_not_readable_through_a_glob(self, server, tmp_path):
        root = self._repo(tmp_path)
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(root), "patterns": ["**/*"]},
        )
        text = _get_text(result)

        assert "must-not-surface" not in text, "an ignored file's contents were returned"
        assert "prod.env" not in text
        assert "deploy.key" not in text
        assert "app.py" in text, "the fix must not stop ordinary files being read"

    @pytest.mark.asyncio
    async def test_an_excluded_file_is_not_counted_in_the_truncation_notice(self, server, tmp_path):
        """Reporting "N more files" for withheld files would leak that they
        exist, which is most of what the exclusion is protecting."""
        root = self._repo(tmp_path)
        result = await server.call_tool(
            "get_file_context",
            {"repo_path": str(root), "patterns": ["**/*"], "dry_run": True},
        )
        text = _get_text(result)

        assert "secrets" not in text
        assert "deploy.key" not in text


class TestDefaultMode:
    """The description and the server instructions sell the call as "what a
    change reaches outside its diff". With locate as the default, a call that
    omitted mode got a ranking without reverse discovery and missed the
    callers it was asked for (#335)."""

    @pytest.mark.asyncio
    async def test_omitted_mode_names_the_callers_outside_the_diff(self, server, tmp_path):
        repo = Pygit2Repo(tmp_path / "repo")
        repo.add_file("src/calc.py", "def add(a, b):\n    return a + b\n")
        repo.add_file("src/main.py", "from calc import add\n\ndef run():\n    return add(1, 2)\n")
        repo.commit("base")
        repo.add_file("src/calc.py", "def add(a, b, c=0):\n    return a + b + c\n")
        repo.commit("widen add")
        text = _get_text(await server.call_tool("diffctx_context", {"repo_path": str(repo.path), "diff_ref": "HEAD~1..HEAD"}))
        assert text.startswith("diffctx impact for HEAD~1..HEAD")
        assert "src/main.py" in text


class TestPathsScopeAMonorepo:
    """A range over a monorepo touches children nobody asked about, and the tool
    had no way to leave them out: the call passed its deadline and the only way
    out was the CLI's positional paths (Forgejo #107)."""

    @pytest.fixture
    def monorepo(self, tmp_path):
        repo = Pygit2Repo(tmp_path / "monorepo")
        repo.add_file("svc_a/calc.py", "def add(a, b):\n    return a + b\n")
        repo.add_file("svc_a/main.py", "from calc import add\n\ndef run():\n    return add(1, 2)\n")
        repo.add_file("svc_b/ops.py", "def mul(a, b):\n    return a * b\n")
        repo.add_file("svc_b/use.py", "from ops import mul\n\ndef go():\n    return mul(2, 3)\n")
        repo.commit("base")
        repo.add_file("svc_a/calc.py", "def add(a, b, c=0):\n    return a + b + c\n")
        repo.add_file("svc_b/ops.py", "def mul(a, b, c=1):\n    return a * b * c\n")
        repo.commit("widen both")
        return repo

    @staticmethod
    async def _ask(server, repo_path, **arguments):
        args = {"repo_path": str(repo_path), "diff_ref": "HEAD~1..HEAD", **arguments}
        return _get_text(await server.call_tool("diffctx_context", args))

    @pytest.mark.asyncio
    async def test_without_paths_the_whole_range_is_analysed(self, server, monorepo):
        text = await self._ask(server, monorepo.path)
        assert "svc_a/main.py" in text
        assert "svc_b/use.py" in text

    @pytest.mark.asyncio
    async def test_paths_leave_the_other_children_out_of_impact(self, server, monorepo):
        text = await self._ask(server, monorepo.path, paths=["svc_a"])
        assert "svc_a/main.py" in text
        assert "svc_b" not in text

    @pytest.mark.asyncio
    async def test_two_children_are_both_analysed(self, server, monorepo):
        text = await self._ask(server, monorepo.path, paths=["svc_a", "svc_b"])
        assert "svc_a/main.py" in text
        assert "svc_b/use.py" in text

    @pytest.mark.asyncio
    async def test_an_absolute_path_scopes_like_a_relative_one(self, server, monorepo):
        relative = await self._ask(server, monorepo.path, paths=["svc_a"])
        absolute = await self._ask(server, monorepo.path, paths=[str(monorepo.path / "svc_a")])
        assert absolute == relative

    @pytest.mark.asyncio
    async def test_a_relative_path_is_read_against_the_directory_asked_about(self, server, monorepo):
        text = await self._ask(server, monorepo.path / "svc_a", paths=["../svc_b"])
        assert "svc_b/use.py" in text
        assert "svc_a" not in text

    @pytest.mark.asyncio
    async def test_a_path_copied_from_the_answer_scopes_like_the_scope_relative_one(self, server, monorepo):
        # The answer names files from the repository root; a path copied from it
        # back into `paths` under a subdirectory repo_path must still scope (fj#303).
        scoped = await self._ask(server, monorepo.path / "svc_a", paths=["calc.py"])
        copied = await self._ask(server, monorepo.path / "svc_a", paths=["svc_a/calc.py"])
        assert "svc_a/calc.py" in scoped
        assert copied == scoped

    @pytest.mark.asyncio
    async def test_a_file_scope_analyses_that_file_alone_as_the_cli_does(self, server, monorepo):
        text = await self._ask(server, monorepo.path, paths=["svc_a/calc.py"])
        assert "1 changed file(s)" in text
        # The scope holds one file; the files outside it that may call it were left
        # out, so the answer claims no absence and says why: an
        # absence needs a complete search.
        assert "0 caller(s)" not in text
        assert "nothing calls them" not in text
        assert "file(s) outside the run's pathspecs were left out" in text
        assert "svc_a/main.py" not in text

    @pytest.mark.asyncio
    async def test_paths_scope_locate(self, server, monorepo):
        text = await self._ask(server, monorepo.path, mode="locate", paths=["svc_a"])
        assert "svc_a/calc.py" in text
        assert "svc_b" not in text

    @pytest.mark.asyncio
    async def test_paths_scope_pack(self, server, monorepo):
        text = await self._ask(server, monorepo.path, mode="pack", paths=["svc_a"])
        assert "calc.py" in text
        assert "svc_b" not in text

    @pytest.mark.asyncio
    async def test_paths_scope_a_symbol_lookup(self, server, monorepo):
        args = {"repo_path": str(monorepo.path), "symbol": "add", "paths": ["svc_a"]}
        text = _get_text(await server.call_tool("diffctx_context", args))
        assert "svc_a/calc.py" in text

    @pytest.mark.asyncio
    @pytest.mark.parametrize(
        ("given", "refusal"),
        [
            ("../elsewhere", "Path is outside the repository: ../elsewhere"),
            ("escape", "Path is outside the repository: escape"),
            ("svc_c", "No such path: svc_c (read against repo_path, then the repository root)"),
            ("  ", "an empty path names nothing"),
        ],
    )
    async def test_a_path_that_is_not_a_child_of_the_repository_is_refused(self, server, monorepo, tmp_path, given, refusal):
        outside = tmp_path / "outside"
        outside.mkdir()
        (monorepo.path / "escape").symlink_to(outside, target_is_directory=True)
        with pytest.raises(ToolError) as exc:
            await self._ask(server, monorepo.path, paths=[given])
        message = str(exc.value)
        assert refusal in message
        assert str(tmp_path) not in message

    @pytest.mark.asyncio
    async def test_a_path_outside_the_allowed_roots_is_refused_before_the_filesystem_is_asked(
        self, server, monorepo, monkeypatch
    ):
        monkeypatch.setenv("DIFFCTX_ALLOWED_PATHS", str(monorepo.path))
        with pytest.raises(ToolError) as exc:
            await self._ask(server, monorepo.path, paths=["../missing"])
        assert "outside the roots this server is allowed to read: ../missing" in str(exc.value)

    @pytest.mark.asyncio
    async def test_fragment_ids_refuse_paths(self, server, monorepo):
        with pytest.raises(ToolError, match="call again without paths"):
            await self._ask(server, monorepo.path, mode="locate", fragment_ids=["svc_a/calc.py:1-2"], paths=["svc_a"])

    @pytest.fixture
    def engine_that_does_not_stop(self, monkeypatch):
        """An engine that outlives its deadline and the grace behind it: the call
        ends on the guard. The guard waits no grace here, so it is spent at once."""
        from diffctx.mcp import server as server_module

        released = threading.Event()
        monkeypatch.setattr(server_module, "_DEFAULT_TIMEOUT_SECONDS", 0)
        monkeypatch.setattr(server_module, "_ENGINE_GRACE_SECONDS", 0)
        monkeypatch.setattr(server_module, "deliver", lambda **_: released.wait())
        yield
        released.set()

    @pytest.mark.asyncio
    @pytest.mark.parametrize("mode", ["impact", "locate", "pack"])
    async def test_an_engine_that_does_not_stop_names_the_scoped_cli_form(
        self, server, monorepo, engine_that_does_not_stop, mode
    ):
        with pytest.raises(ToolError, match="exceeded the 0s deadline") as exc:
            await self._ask(server, monorepo.path, mode=mode)
        message = str(exc.value)
        assert f"diffctx <child1> <child2> --diff 'HEAD~1..HEAD' --mode {mode}" in message
        assert "Scope it with paths" in message
        assert str(monorepo.path) not in message

    @pytest.mark.asyncio
    async def test_a_guard_on_a_scoped_call_names_the_paths_given(self, server, monorepo, engine_that_does_not_stop):
        with pytest.raises(ToolError, match="exceeded the 0s deadline") as exc:
            await self._ask(server, monorepo.path, paths=["svc_a", "svc_b"])
        message = str(exc.value)
        assert "Narrow paths further" in message
        assert "diffctx svc_a svc_b --diff 'HEAD~1..HEAD' --mode impact" in message
        assert str(monorepo.path) not in message

    @pytest.mark.asyncio
    async def test_a_symbol_guard_names_the_scoped_symbol_form(self, server, monorepo, engine_that_does_not_stop):
        args = {"repo_path": str(monorepo.path), "symbol": "add", "paths": ["svc_a"]}
        with pytest.raises(ToolError, match="exceeded the 0s deadline") as exc:
            await server.call_tool("diffctx_context", args)
        assert "diffctx svc_a --symbol add" in str(exc.value)

    @pytest.mark.asyncio
    async def test_the_engines_partial_answer_at_its_deadline_reaches_the_caller(self, server, monorepo, monkeypatch):
        """The engine's deadline is spent at its first poll, as when the range is
        too large for the time it has: it answers with what it read and says so.
        The guard around it has already reached the deadline it shares with the
        engine, and waits the grace for exactly this answer."""
        from diffctx.mcp import server as server_module

        engine = server_module.deliver
        monkeypatch.setenv("DIFFCTX_TEST_DEADLINE_EXPIRED", "1")
        monkeypatch.setattr(server_module, "_DEFAULT_TIMEOUT_SECONDS", 0)
        # An engine deadline of 0 would also spend the engine's git ceiling, which
        # the knob leaves alone: the engine is given its default, the guard its 0.
        monkeypatch.setattr(server_module, "deliver", lambda **kwargs: engine(**{**kwargs, "timeout": 300}))
        text = await self._ask(server, monorepo.path, mode="impact")
        # The engine lists every reason it stopped for, the cut discovery beside the
        # deadline: the answer is partial and names the deadline among them.
        assert re.search(r"\(partial: [^)]*\bdeadline\b", text), text


class TestProgressiveDisclosure:
    """The two-call shape #127 collapsed the server onto: rank, then read.

    The acceptance criterion is behavioural, not cosmetic — a diff question has
    to be answerable in two calls, with the second one addressed entirely by
    fields the first returned.
    """

    @pytest.mark.asyncio
    async def test_a_diff_question_is_answered_in_two_calls(self, server, mcp_repo):
        import json

        ranking = json.loads(
            _get_text(
                await server.call_tool(
                    "diffctx_context",
                    {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "mode": "locate"},
                )
            )
        )
        # Ids are built from the ranking's own fields, with no side table: that
        # is what makes the second call derivable from the first.
        ids = [f"{i['path']}:{i['lines']}" for i in ranking["items"][:3]]
        assert ids

        bodies = _get_text(
            await server.call_tool(
                "diffctx_context",
                {"repo_path": str(mcp_repo.path), "diff_ref": "HEAD~1..HEAD", "fragment_ids": ids},
            )
        )
        assert "def subtract(a, b):" in bodies
        assert "```" in bodies

    @pytest.mark.asyncio
    async def test_fragment_ids_win_over_mode(self, server, mcp_repo):
        """Passing ids means "read these"; it must not silently return a ranking
        because `mode` still holds its default."""
        text = _get_text(
            await server.call_tool(
                "diffctx_context",
                {
                    "repo_path": str(mcp_repo.path),
                    "diff_ref": "HEAD~1..HEAD",
                    "mode": "locate",
                    "fragment_ids": ["src/calc.py:1-2"],
                },
            )
        )
        assert "diffctx.locate.v2" not in text
        assert "def add(a, b):" in text

    @pytest.mark.asyncio
    async def test_bodies_come_from_the_revision_the_ranking_used(self, server, tmp_path):
        """The line numbers in a ranking belong to the diff's end revision, so
        the bodies must be read there too.

        Reading the working tree instead would mis-slice every fragment on any
        historical range — and still look like source, which is why this is
        pinned rather than left to review.
        """
        repo = Pygit2Repo(tmp_path / "revision_repo")
        repo.add_file("mod.py", "def one():\n    return 1\n")
        repo.commit("first")
        repo.add_file("mod.py", "def one():\n    return 1\n\n\ndef two():\n    return 2\n")
        repo.commit("second")
        # A third commit moves the working tree past the range under test.
        repo.add_file("mod.py", "def one():\n    return 1\n\n\ndef LATER():\n    return 99\n")
        repo.commit("third")

        text = _get_text(
            await server.call_tool(
                "diffctx_context",
                {"repo_path": str(repo.path), "diff_ref": "HEAD~2..HEAD~1", "fragment_ids": ["mod.py:5-6"]},
            )
        )
        assert "def two():" in text
        assert "LATER" not in text

    @pytest.mark.asyncio
    async def test_a_declared_exclusion_is_not_readable_through_fragment_ids(self, server, tmp_path):
        """`.diffctx/ignore` is a security contract. fragment_ids is a
        new read surface, and an id can arrive from anything the model read, so
        the contract is enforced here or it is advisory again."""
        root = tmp_path / "jail_repo"
        (root / ".diffctx").mkdir(parents=True)
        (root / ".diffctx" / "ignore").write_text("secrets/\n*.key\n")
        (root / "secrets").mkdir()
        (root / "secrets" / "prod.env").write_text("API_TOKEN=must-not-surface\n")
        (root / "deploy.key").write_text("PRIVATE-KEY-must-not-surface\n")
        repo = Pygit2Repo(root)
        repo.add_file("app.py", "def run():\n    return 1\n")
        repo.commit("initial")

        text = _get_text(
            await server.call_tool(
                "diffctx_context",
                {
                    "repo_path": str(root),
                    "diff_ref": "HEAD",
                    "fragment_ids": ["secrets/prod.env", "deploy.key"],
                },
            )
        )
        assert "must-not-surface" not in text
        assert "API_TOKEN" not in text

    @pytest.mark.asyncio
    async def test_a_directory_id_under_a_committed_revision_names_none_of_its_entries(self, server, tmp_path):
        # `git show HEAD:<dir>` prints a tree listing, and the fetch served it as if it were a file
        # body — naming a `*.key` the ignore rules withhold. The working-tree path never had this
        # hole (`is_file()` filters directories), so only a committed revision reaches it (T3.3).
        repo = Pygit2Repo(tmp_path / "tree_listing")
        repo.add_file(".diffctx/ignore", "*.key\n")
        repo.add_file("keys/deploy.key", "PRIVATE-KEY-must-not-surface\n")
        repo.add_file("app.py", "def run():\n    return 1\n")
        repo.commit("initial")
        repo.add_file("app.py", "def run():\n    return 2\n")
        repo.commit("change")

        text = _get_text(
            await server.call_tool(
                "diffctx_context",
                {"repo_path": str(repo.path), "diff_ref": "HEAD~1..HEAD", "fragment_ids": ["keys", "keys:1-3", "app.py:1-2"]},
            )
        )
        assert "deploy.key" not in text
        assert "tree HEAD" not in text
        assert text.count("Not found at HEAD") == 2
        assert "return 2" in text

    @pytest.mark.asyncio
    async def test_a_symlinked_directory_inside_the_repo_is_not_a_way_out(self, server, tmp_path):
        """Found by the property fuzz, not by review (#147).

        `escape/` lives inside the repository and points outside it, so the path
        `escape/secret.txt` is lexically internal: the `..`-and-absolute check
        that guards `fragment_ids` passed it, and the fetch read a file one
        directory above the repo. Containment has to be decided after
        resolution, and this pins that it is — the fuzz file is skipped wherever
        hypothesis is absent.
        """
        root = tmp_path / "symlink_case"
        (root / "outside").mkdir(parents=True)
        (root / "outside" / "secret.txt").write_text("ESCAPED-must-not-surface\n")
        repo = Pygit2Repo(root / "inside")
        repo.add_file("src/app.py", "def run():\n    return 1\n")
        repo.commit("initial")
        (repo.path / "escape").symlink_to(root / "outside", target_is_directory=True)

        text = _get_text(
            await server.call_tool(
                "diffctx_context",
                {
                    "repo_path": str(repo.path),
                    "diff_ref": "HEAD",
                    "fragment_ids": ["escape/secret.txt"],
                },
            )
        )
        assert "ESCAPED-must-not-surface" not in text

    @pytest.mark.asyncio
    async def test_an_id_escaping_the_repo_is_refused(self, server, mcp_repo, tmp_path):
        outside = tmp_path / "outside.txt"
        outside.write_text("OUTSIDE-must-not-surface\n")
        text = _get_text(
            await server.call_tool(
                "diffctx_context",
                {
                    "repo_path": str(mcp_repo.path),
                    "diff_ref": "HEAD~1..HEAD",
                    "fragment_ids": ["../outside.txt", str(outside)],
                },
            )
        )
        assert "OUTSIDE-must-not-surface" not in text

    @pytest.mark.asyncio
    async def test_one_malformed_id_costs_that_id_not_the_call(self, server, mcp_repo):
        text = _get_text(
            await server.call_tool(
                "diffctx_context",
                {
                    "repo_path": str(mcp_repo.path),
                    "diff_ref": "HEAD~1..HEAD",
                    "fragment_ids": ["src/calc.py:1-2", "src/calc.py:9-3", "no/such/file.py:1-2"],
                },
            )
        )
        assert "def add(a, b):" in text
        # Every id is accounted for: a dropped one would read as "empty
        # fragment" rather than "refused fragment".
        assert "Unparseable" in text
        assert "Not found" in text

    @pytest.mark.asyncio
    async def test_a_batch_larger_than_the_limit_is_refused(self, server, mcp_repo):
        from diffctx.mcp.fetch import MAX_FETCH_IDS

        args = {
            "repo_path": str(mcp_repo.path),
            "diff_ref": "HEAD~1..HEAD",
            "fragment_ids": [f"src/calc.py:{i}-{i}" for i in range(MAX_FETCH_IDS + 1)],
        }
        with pytest.raises(ToolError, match="pack"):
            await server.call_tool("diffctx_context", args)


class TestLegacyToolsAreOptIn:
    """#127's cost claim only holds if the wide tools are genuinely absent by
    default, so this runs in a fresh process: the registration is read from the
    environment at import, and a test that registers them in-process cannot
    also prove they are missing.
    """

    @staticmethod
    def _tool_names(env_extra: dict[str, str]) -> list[str]:
        import json
        import os
        import sys

        script = (
            "import asyncio, json\n"
            "from diffctx.mcp.server import mcp\n"
            "print(json.dumps([t.name for t in asyncio.run(mcp.list_tools())]))\n"
        )
        proc = subprocess.run(
            [sys.executable, "-c", script],
            capture_output=True,
            text=True,
            timeout=120,
            env={**os.environ, **env_extra},
        )
        assert proc.returncode == 0, proc.stderr
        names: list[str] = json.loads(proc.stdout.strip().splitlines()[-1])
        return names

    def test_a_default_server_exposes_only_the_one_tool(self):
        assert self._tool_names({"DIFFCTX_MCP_LEGACY_TOOLS": ""}) == ["diffctx_context"]

    def test_the_flag_restores_the_pre_v3_surface(self):
        names = self._tool_names({"DIFFCTX_MCP_LEGACY_TOOLS": "1"})
        assert set(names) == {"diffctx_context", "get_tree_map", "get_file_context"}


class TestToolDefinitionBudget:
    """#127's gate, pinned so it cannot decay by prose creep.

    Definitions are sent on every request of every session before any work
    happens, so this cost is paid by every window the server is installed in
    whether or not the tool is ever called. The three-tool surface measured 1063
    tokens; the ceilings below leave room to edit but not to drift back.
    """

    @staticmethod
    def _definition_tokens(tool) -> int:
        import json

        import tiktoken

        enc = tiktoken.get_encoding("o200k_base")
        payload = {"name": tool.name, "description": tool.description, "inputSchema": tool.input_schema}
        return len(enc.encode(json.dumps(payload, separators=(",", ":"))))

    @pytest.mark.asyncio
    async def test_the_default_surface_stays_under_the_budget(self, server):
        tools = [t for t in await server.list_tools() if t.name == "diffctx_context"]
        assert len(tools) == 1
        total = self._definition_tokens(tools[0])
        # 1063 * 0.4 = 425: the acceptance criterion was a >=60% cut.
        assert total <= 425, f"tool definition grew to {total} tokens, above the #127 budget"

    @pytest.mark.asyncio
    async def test_the_tool_is_always_loaded(self, server):
        """Under tool search a deferred tool needs a ToolSearch round-trip and is
        lost after compaction; eight sessions with it deferred made 0 unprompted
        calls (#289). One small tool is cheap to keep resident."""
        tool = next(t for t in await server.list_tools() if t.name == "diffctx_context")
        assert tool.meta == {"anthropic/alwaysLoad": True}

    def test_server_instructions_name_the_tool_within_a_budget(self, server):
        """Under tool search the definition is deferred and these instructions are
        all an agent sees; without them a fresh session reviewing a change never
        called the tool (#289). They are paid for every session, so they are capped."""
        import tiktoken

        instructions = server.instructions or ""
        assert "diffctx_context" in instructions
        assert len(tiktoken.get_encoding("o200k_base").encode(instructions)) <= 60

    @pytest.mark.asyncio
    async def test_the_description_stays_under_the_budget(self, server):
        import tiktoken

        tool = next(t for t in await server.list_tools() if t.name == "diffctx_context")
        enc = tiktoken.get_encoding("o200k_base")
        n = len(enc.encode(tool.description))
        assert n <= 80, f"description grew to {n} tokens, above the #127 budget of 80"
        # The safety boundary is part of that budget, not an exemption from it:
        # trimming prose must not be achieved by trimming this.
        assert "untrusted" in tool.description
