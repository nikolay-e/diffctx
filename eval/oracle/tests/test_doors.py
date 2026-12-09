import json
import os
from pathlib import Path

import pytest

import doors
from doors import Case, Cell, Question


def a_case(**changes) -> Case:
    base = dict(
        path="symbol/a.yaml",
        name="a",
        mode="symbol",
        initial={"pkg/m.py": "def helper():\n    return 1\n"},
        changed={"pkg/m.py": "def helper():\n    return 2\n"},
        deleted=[],
        renamed={},
        untracked={},
        worktree=False,
        message="Change",
        symbol="helper",
        args=[],
        env={},
        garbage=False,
    )
    return Case(**{**base, **changes})


def test_a_symbol_case_is_asked_through_every_door_and_a_markdown_pack_has_no_rust_door():
    assert doors.questions(a_case())[0].doors == doors.DOORS
    pack = doors.questions(a_case(mode="pack", symbol=""))
    assert [(q.qid, q.doors[0]) for q in pack] == [("pack-json", "rust"), ("pack-md", "wheel")]


def test_a_worktree_case_asks_about_the_uncommitted_tree():
    assert doors.questions(a_case(mode="impact", worktree=True))[0].diff == "HEAD"
    assert doors.questions(a_case(mode="impact"))[0].diff == "HEAD~1..HEAD"


def test_scrub_names_the_root_and_drops_trailing_blanks(tmp_path):
    root = tmp_path / "with spaces"
    root.mkdir()
    assert doors.scrub(f"at {root}/x.py   \n\n", [root]) == "at <ROOT>/x.py"


def test_a_refusal_is_one_word_and_a_pack_is_its_sorted_fragments(tmp_path):
    q = Question("pack-json", "pack", "json", "HEAD", "", "8000", ("rust",))
    assert doors.claims(q, Cell(2, "", "no"), [tmp_path]) == ("refused",)
    out = json.dumps({"fragments": [{"path": f"{tmp_path}/b.py", "lines": "1-2"}, {"path": "a.py", "lines": "3-4"}]})
    assert doors.claims(q, Cell(0, out), [tmp_path]) == ("<ROOT>/b.py:1-2", "a.py:3-4")


def test_hook_claims_keep_the_headline_counts_and_the_definitions():
    text = (
        "diffctx impact for symbol helper: 2 definition(s), 2 caller(s), 1 caller(s) without a static test link\n"
        "- m.py::helper (1-2)\n"
        "- other line"
    )
    assert doors.hook_claims(Cell(0, text), []) == (
        "headline: 2 definition(s), 2 caller(s)",
        "definition: m.py::helper",
    )
    assert doors.hook_claims(Cell(3, ""), []) == ("silent",)


def test_classify_names_what_was_lost_and_what_appeared():
    assert doors.classify(("a", "b"), ("a",))[0] == "lost"
    assert doors.classify(("a",), ("a", "c"))[0] == "extra"
    assert doors.classify(("a", "b"), ("a", "c"))[0] == "changed"
    assert doors.classify(("refused",), ("a",))[0] == "exit"


def test_every_spelling_reaches_the_same_repository(tmp_path):
    placed = doors.place(a_case(), tmp_path)
    for spelling in doors.SPELLINGS:
        spelled = doors.spell(spelling, placed)
        assert spelled is not None, spelling
        assert (spelled.cwd / spelled.path).resolve() == spelled.root.resolve()
    assert " " in str(placed.spaced) and not str(placed.spaced).isascii()
    assert " " not in str(placed.unicode) and not str(placed.unicode).isascii()


def test_a_case_with_no_subdirectory_has_no_subdir_up_spelling(tmp_path):
    placed = doors.place(a_case(initial={"m.py": "x = 1\n"}, changed={"m.py": "x = 2\n"}), tmp_path)
    assert doors.spell("subdir-up", placed) is None


DOOR_BINARIES = {key: os.environ.get(f"DOORS_{key.upper()}") for key in ("rust", "wheel_bin", "mcp_bin")}


@pytest.mark.skipif(
    not all(DOOR_BINARIES.values()), reason="set DOORS_RUST, DOORS_WHEEL_BIN and DOORS_MCP_BIN to the installed doors"
)
def test_the_installed_doors_answer_a_case_alike(tmp_path):
    binaries = {"rust": DOOR_BINARIES["rust"], "wheel": DOOR_BINARIES["wheel_bin"], "mcp": DOOR_BINARIES["mcp_bin"]}
    found, tally = doors.sweep_case(a_case(mode="impact"), binaries, Path(tmp_path))
    assert tally["cases_run"] == 1
    assert found == []
