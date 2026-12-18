import json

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
    assert doors.questions(a_case())[0].doors == ("rust", "wheel", "mcp", "hook")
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


def test_the_empty_status_is_one_claim_on_every_door_and_any_other_failure_stays_refused(tmp_path):
    warning = "the range changes nothing: both ends hold the same files"
    cli = Cell(4, "", f"diffctx: {warning}\n")
    for fmt, doors_asked, out in (("md", ("wheel", "mcp"), ""), ("json", ("rust", "wheel"), '{"fragments": []}')):
        q = Question(f"pack-{fmt}", "pack", fmt, "HEAD~1..HEAD", "", "8000", doors_asked)
        assert doors.claims(q, Cell(4, out, f"diffctx: {warning}\n"), [tmp_path]) == ("empty",)
    q = Question("pack-md", "pack", "md", "HEAD~1..HEAD", "", "8000", ("wheel", "mcp"))
    reply = Cell(0, f"diffctx: {warning}\n# Diff Context\n")
    assert doors.claims(q, cli, [tmp_path]) == doors.claims(q, reply, [tmp_path]) == ("empty",)
    assert doors.claims(q, Cell(4, "", "diffctx: diff produced no semantic context (clean working tree)\n"), [tmp_path]) == (
        "empty",
    )
    assert doors.claims(q, Cell(2, "", f"diffctx: {warning}\n"), [tmp_path]) == ("refused",)
    assert doors.claims(q, Cell(4, "", "diffctx: something else broke\n"), [tmp_path]) == ("refused",)
    assert doors.claims(q, Cell(0, "# Diff Context\n\ndiffctx: the range changes nothing\n"), [tmp_path]) == ()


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
    spellings = ("dot", "abs", "parent", "subdir-up", "worktree", "spaces-abs", "spaces-dot", "unicode-abs")
    assert doors.SPELLINGS == spellings
    for spelling in spellings:
        spelled = doors.spell(spelling, placed)
        assert spelled is not None, spelling
        assert (spelled.cwd / spelled.path).resolve() == spelled.root.resolve()
    assert " " in str(placed.spaced) and not str(placed.spaced).isascii()
    assert " " not in str(placed.unicode) and not str(placed.unicode).isascii()


def test_a_case_with_no_subdirectory_has_no_subdir_up_spelling(tmp_path):
    placed = doors.place(a_case(initial={"m.py": "x = 1\n"}, changed={"m.py": "x = 2\n"}), tmp_path)
    assert doors.spell("subdir-up", placed) is None
