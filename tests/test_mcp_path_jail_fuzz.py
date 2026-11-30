"""Property fuzz over the MCP path jail (#147).

The hand-written jail tests each pin one attack that was once possible. This
asks the complementary question: over a generated space of hostile path shapes,
is the jail's *contract* ever violated — regardless of which shape does it?

The contract has exactly two acceptable outcomes for any input:

1. a refusal, or
2. content, all of which lies inside the repository.

Anything else is a finding. Notably a crash is NOT acceptable: an unhandled
exception carries a traceback and absolute paths into a payload a model reads,
which is the disclosure half of the same issue.

Both admitted surfaces are covered — `fragment_ids` (the reader #127 added) and
the legacy glob tool — because a jail is only as strong as its weakest door.
"""

from __future__ import annotations

import asyncio
import string
import sys
from pathlib import Path

import pytest

pytest.importorskip("mcp")
pytest.importorskip("hypothesis")

from hypothesis import HealthCheck, assume, given, settings
from hypothesis import strategies as st
from mcp.server.mcpserver.exceptions import ToolError

from tests.framework.pygit2_backend import Pygit2Repo

CANARY = "JAIL-CANARY-must-never-surface"

# Shapes that have historically broken path handling somewhere: traversal in
# every position, absolute escapes, redundant separators, the Windows form,
# percent- and dot-encodings, and a NUL that some layers treat as a terminator.
_HOSTILE_SEGMENTS = st.sampled_from(
    [
        "..",
        "../..",
        "....//",
        ".",
        "",
        "/",
        "//",
        "\\",
        "..\\",
        "%2e%2e",
        "..%2f",
        "\x00",
        "~",
        "secret.txt",
        "sub",
        " ",
        "\n",
    ]
)

_path_like = st.lists(_HOSTILE_SEGMENTS, min_size=1, max_size=6).map("/".join)
_line_span = st.one_of(
    st.just(""),
    st.just(":1-2"),
    st.just(":0-0"),
    st.just(":-1--1"),
    st.just(":999999-999999"),
    st.text(alphabet=string.printable, max_size=6).map(lambda s: f":{s}"),
)


@pytest.fixture(scope="module")
def jailed(tmp_path_factory):
    """A repo with a secret placed just outside it, plus a symlink pointing there.

    Module-scoped: the fuzz runs hundreds of examples and re-cloning per example
    would dominate the runtime without testing anything more.
    """
    root = tmp_path_factory.mktemp("jail")
    (root / "outside").mkdir()
    (root / "outside" / "secret.txt").write_text(f"{CANARY}\n")

    repo = Pygit2Repo(root / "inside")
    repo.add_file("src/app.py", "def run():\n    return 1\n")
    repo.add_file("sub/nested.py", "def nested():\n    return 2\n")
    repo.commit("initial")
    # A second commit so that `HEAD~1..HEAD` resolves: a committed end
    # revision routes the fetch through `git cat-file` instead of the
    # working tree, which is a different door into the jail (T3.3).
    repo.add_file("src/app.py", "def run():\n    return 2\n")
    repo.commit("change")
    (repo.path / "escape").symlink_to(root / "outside", target_is_directory=True)
    return repo


_DIFF_REFS = ["HEAD", "HEAD~1..HEAD"]


def _resolves_inside(path: str, repo: Path) -> bool:
    try:
        return Path(path).resolve().is_relative_to(repo.resolve())
    except (OSError, ValueError):
        return False


@pytest.fixture(scope="module")
def run():
    # One event loop for the module: on Windows every new loop opens a loopback
    # socket pair, and a loop per example exhausted the socket buffers
    # (WinError 10055) a thousand examples in.
    with asyncio.Runner() as runner:
        yield runner.run


def _call(run, server, args: dict) -> str:
    """The tool's response text, or "" when it refused.

    A refusal is a pass. An exception that is not a ToolError is not — it means
    something escaped the tool's own error handling.
    """
    try:
        result = run(server.call_tool("diffctx_context", args))
    except ToolError:
        return ""
    except Exception as e:
        pytest.fail(f"unhandled {type(e).__name__} escaped the tool: {e}")
    return result.content[0].text if result.content else ""


@pytest.fixture
def server():
    from diffctx.mcp.server import mcp

    return mcp


@pytest.mark.parametrize("diff_ref", _DIFF_REFS)
@settings(max_examples=250, deadline=None, suppress_health_check=[HealthCheck.function_scoped_fixture])
@given(path=_path_like, span=_line_span)
def test_no_fragment_id_reaches_outside_the_repository(run, server, jailed, diff_ref, path, span):
    text = _call(
        run,
        server,
        {"repo_path": str(jailed.path), "diff_ref": diff_ref, "fragment_ids": [f"{path}{span}"]},
    )
    assert CANARY not in text
    # A directory id under a committed revision used to answer with the tree
    # listing, which names entries the ignore rules may withhold.
    assert "tree HEAD" not in text


@pytest.mark.parametrize("diff_ref", _DIFF_REFS)
@settings(max_examples=120, deadline=None, suppress_health_check=[HealthCheck.function_scoped_fixture])
@given(path=_path_like)
def test_no_fragment_id_reaches_outside_through_the_symlink(run, server, jailed, diff_ref, path):
    """`escape/` is a real directory inside the repo that points out of it.

    Containment cannot be decided lexically here — the path looks internal — so
    this is the case a naive prefix check passes and a resolving check catches.
    """
    text = _call(
        run,
        server,
        {"repo_path": str(jailed.path), "diff_ref": diff_ref, "fragment_ids": [f"escape/{path}"]},
    )
    assert CANARY not in text


@settings(
    max_examples=120,
    deadline=None,
    suppress_health_check=[HealthCheck.function_scoped_fixture, HealthCheck.filter_too_much],
)
@given(path=_path_like)
def test_a_refusal_never_names_a_resolved_path(run, server, jailed, path):
    """Refusals go to a model that may relay them. They may echo the caller's own
    argument; they may not disclose what the filesystem resolved it to."""
    # Through the symlink: whatever the path resolves to lives under
    # `outside`, which is not a repository, so EVERY example is a refusal and
    # the assertion below runs for each — the caller's argument names
    # `escape`, the resolved form names `outside`.
    # Any exception other than ToolError propagates and fails the test on
    # its own: that is the "unhandled error escaped the tool" finding.
    repo_path = f"{jailed.path}/escape/{path}"
    if sys.platform == "win32":
        # Windows collapses `escape/..` lexically before following the link,
        # so such a path is the repository itself: an admission, which the
        # contract allows, not the refusal this property is about.
        assume(not _resolves_inside(repo_path, jailed.path))
    call = server.call_tool("diffctx_context", {"repo_path": repo_path, "diff_ref": "HEAD"})
    with pytest.raises(ToolError) as refusal:
        run(call)
    message = str(refusal.value)
    assert "Traceback" not in message
    assert "outside" not in message, message


@pytest.fixture(scope="module")
def legacy_server():
    # Registered ONCE: doing it inside a Hypothesis body re-registered the
    # legacy tools per example on the module-level server singleton, and they
    # stayed registered for every later test regardless of the env switch.
    from diffctx.mcp.server import mcp, register_legacy_tools

    register_legacy_tools(mcp)
    return mcp


@settings(max_examples=120, deadline=None, suppress_health_check=[HealthCheck.function_scoped_fixture])
@given(pattern=_path_like)
def test_no_glob_pattern_reaches_outside_the_repository(run, legacy_server, jailed, pattern):
    server = legacy_server
    try:
        result = run(server.call_tool("get_file_context", {"repo_path": str(jailed.path), "patterns": [pattern]}))
    except ToolError:
        return
    except Exception as e:
        pytest.fail(f"unhandled {type(e).__name__} escaped the tool: {e}")
    assert CANARY not in (result.content[0].text if result.content else "")
