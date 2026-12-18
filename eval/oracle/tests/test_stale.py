from pathlib import Path

from changed import ChangedDefinition
from model import Relation
from scipindex import Index
from stale import pairing, renamed_answer, still_named
from truth import Snapshot

BASE = """def _old():
    return 1


def caller():
    return _old()


def rewritten():
    return _old()


def untouched():
    return _old()


def gone():
    return _old()
"""
HEAD = """def caller():
    return 2


def rewritten():
    return _old()


def untouched():
    return _old()
"""


def use(name: str) -> Relation:
    return Relation(f"m.py::{name}", "m.py::_old", "calls", 2)


def test_a_removed_definition_is_scored_against_head_where_only_what_still_names_it_is_stale(tmp_path: Path):
    snapshots = {}
    for side, text in (("base", BASE), ("head", HEAD)):
        (tmp_path / side).mkdir()
        (tmp_path / side / "m.py").write_text(text)
        snapshots[side] = Snapshot(tmp_path / side, Index(), "python")
    base, head = snapshots["base"], snapshots["head"]
    by_name = lambda snap, n: next(d for d in snap.definitions("m.py") if d.name == n)  # noqa: E731
    changed = [
        ChangedDefinition("removed", None, by_name(base, "_old")),
        ChangedDefinition("modified", by_name(head, "caller"), by_name(base, "caller")),
        ChangedDefinition("modified", by_name(head, "rewritten"), by_name(base, "rewritten")),
        ChangedDefinition("removed", None, by_name(base, "gone")),
    ]
    users = [use(n) for n in ("caller", "rewritten", "untouched", "gone")] + [
        Relation("m.py::<module>", "m.py::_old", "reads", 1)
    ]

    kept = still_named(users, head, changed, {"_old"})

    assert [r.from_key for r in kept] == ["m.py::rewritten", "m.py::untouched"]


RENAMED_BASE = "class Base: pass\n\n\nclass ResponseClosed(Base):\n    def __init__(self):\n        self.message = 'closed'\n\n\ndef read():\n    raise ResponseClosed()\n"
RENAMED_HEAD = RENAMED_BASE.replace("ResponseClosed", "StreamClosed")


def test_a_removal_the_answer_pairs_with_a_head_definition_of_the_same_body_is_scored_under_the_pair(tmp_path: Path):
    from compare import compare, make_resolver, parse_answer

    snapshots = {}
    for side, text in (("base", RENAMED_BASE), ("head", RENAMED_HEAD)):
        (tmp_path / side).mkdir()
        (tmp_path / side / "m.py").write_text(text)
        snapshots[side] = Snapshot(tmp_path / side, Index(), "python")
    base, head = snapshots["base"], snapshots["head"]
    removed = next(d for d in base.definitions("m.py") if d.name == "ResponseClosed" and d.kind == "class")
    constructor = next(d for d in base.definitions("m.py") if d.qualname == "ResponseClosed.__init__")
    entry = {"path": "m.py", "symbol": "StreamClosed", "lines": "4-6", "kind": "class", "callers": []}
    entry["callers"] = [{"path": "m.py", "symbol": "read", "lines": "9-10", "weight": 1.0, "evidence": "resolved"}]
    answer = parse_answer({"changed": [entry]}, make_resolver(head.definitions, base.definitions))
    truth = [Relation("m.py::read", removed.key, "instantiates", 10)]

    assert pairing(head, base, removed, list(answer.targets)) == ("m.py::StreamClosed", "m.py::ResponseClosed")
    assert pairing(head, base, constructor, list(answer.targets)) == ("m.py::StreamClosed", "m.py::ResponseClosed")
    unpaired, _ = compare(removed, truth, answer)
    paired = renamed_answer(answer, "m.py::ResponseClosed", "m.py::StreamClosed")
    cells, _ = compare(removed, truth, paired)

    assert (unpaired[0]["fn"], unpaired[0]["fcn"]) == (1, False)  # no entry for the removed name: the answer claims nothing of it
    assert (cells[0]["tp"], cells[0]["fcn"]) == (1, False)
    kept = still_named(truth, head, [ChangedDefinition("removed", None, removed)], {"ResponseClosed", "StreamClosed"})
    assert [r.from_key for r in kept] == ["m.py::read"]  # the user's head version names the new name


def test_a_removal_whose_body_differs_once_the_name_is_set_aside_is_not_paired(tmp_path: Path):
    (tmp_path / "base").mkdir()
    (tmp_path / "head").mkdir()
    (tmp_path / "base" / "m.py").write_text(RENAMED_BASE)
    (tmp_path / "head" / "m.py").write_text(RENAMED_HEAD.replace("'closed'", "'shut'"))
    base, head = Snapshot(tmp_path / "base", Index(), "python"), Snapshot(tmp_path / "head", Index(), "python")
    removed = next(d for d in base.definitions("m.py") if d.name == "ResponseClosed" and d.kind == "class")

    assert pairing(head, base, removed, ["m.py::StreamClosed"]) is None


NAMESPACED = {
    "base": {
        "types.ts": "export type HookEvent = { name: string };\n",
        "use.ts": "import { HookEvent } from './types';\n\nexport function f(e: HookEvent) {\n  return e.name;\n}\n",
    },
    "head": {
        "types.ts": "export namespace PromiseOnly {\n  export type HookEvent = { name: string; async: boolean };\n}\n",
        "use.ts": "import { PromiseOnly } from './types';\n\nexport function f(e: PromiseOnly.HookEvent) {\n  return e.name;\n}\n",
    },
}


def removed_hook_event_readers(tmp_path: Path, use_head: str) -> list[str]:
    snapshots = {}
    for side, files in NAMESPACED.items():
        (tmp_path / side).mkdir(parents=True)
        for name, text in files.items():
            (tmp_path / side / name).write_text(use_head if (side, name) == ("head", "use.ts") else text)
        snapshots[side] = Snapshot(tmp_path / side, Index(), "typescript")
    base, head = snapshots["base"], snapshots["head"]
    removed = base.definitions("types.ts")[0]
    f_base, f_head = base.definitions("use.ts")[0], head.definitions("use.ts")[0]
    truth = [Relation(f_base.key, removed.key, "type_use", 3)]
    return [r.from_key for r in still_named(truth, head, [ChangedDefinition("modified", f_head, f_base)], {removed.name})]


def test_a_use_qualified_by_the_namespace_that_now_holds_the_name_does_not_keep_the_removed_top_level_one(tmp_path: Path):
    assert removed_hook_event_readers(tmp_path, NAMESPACED["head"]["use.ts"]) == []


def test_an_unqualified_use_and_a_use_qualified_by_a_module_still_keep_it(tmp_path: Path):
    bare = NAMESPACED["head"]["use.ts"].replace("PromiseOnly.HookEvent", "HookEvent")
    module = NAMESPACED["head"]["use.ts"].replace("PromiseOnly.HookEvent", "types.HookEvent")

    assert removed_hook_event_readers(tmp_path / "a", bare) == ["use.ts::f"]
    assert removed_hook_event_readers(tmp_path / "b", module) == ["use.ts::f"]


def snapshots_of(tmp_path: Path, base_text: str, head_text: str) -> tuple[Snapshot, Snapshot]:
    snapshots = []
    for side, text in (("base", base_text), ("head", head_text)):
        (tmp_path / side).mkdir()
        (tmp_path / side / "m.py").write_text(text)
        snapshots.append(Snapshot(tmp_path / side, Index(), "python"))
    return snapshots[0], snapshots[1]


def function(name: str) -> str:
    return f"def {name}(x):\n    return x + 1\n"


def paired_with(head: Snapshot, base: Snapshot, name: str, answered: list[str], removed: list[str]) -> str | None:
    by_name = {d.name: d for d in base.definitions("m.py")}
    found = pairing(head, base, by_name[name], answered, [by_name[n] for n in removed])
    return found and found[0]


def test_a_rename_is_paired_with_the_removal_of_the_nearest_name_and_the_other_removal_is_deleted(tmp_path: Path):
    base, head = snapshots_of(tmp_path, "\n\n".join(map(function, ("a_gone", "z_read"))), function("z_reads"))
    removed = ["a_gone", "z_read"]

    assert paired_with(head, base, "z_read", ["m.py::z_reads"], removed) == "m.py::z_reads"
    assert paired_with(head, base, "a_gone", ["m.py::z_reads"], removed) is None  # sorting first gives no claim on the entry


def test_equally_near_names_tie_by_the_removed_key_and_one_entry_pays_one_removal(tmp_path: Path):
    base, head = snapshots_of(tmp_path, "\n\n".join(map(function, ("bb_x", "aa_x"))), function("cc_x"))
    removed = ["bb_x", "aa_x"]

    assert [paired_with(head, base, n, ["m.py::cc_x"], removed) for n in ("aa_x", "bb_x")] == ["m.py::cc_x", None]


def test_pairing_does_not_depend_on_the_order_of_the_entries_or_of_the_removals(tmp_path: Path):
    base, head = snapshots_of(
        tmp_path, "\n\n".join(map(function, ("read_a", "read_b", "gone"))), "\n\n".join(map(function, ("read_aa", "read_bb")))
    )
    removed = ["read_a", "read_b", "gone"]
    entries = ["m.py::read_aa", "m.py::read_bb"]
    expected = {"read_a": "m.py::read_aa", "read_b": "m.py::read_bb", "gone": None}

    for order in (removed, removed[::-1], sorted(removed)):
        for answered in (entries, entries[::-1]):
            assert {n: paired_with(head, base, n, answered, order) for n in removed} == expected
