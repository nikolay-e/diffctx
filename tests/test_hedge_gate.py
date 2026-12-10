"""The scoreboard's hedge gate reads what a case declares, and still flags a real hedge lost.

The real `compare.py`/`judge.py`/`norm.py` over real corpus cases, with the answers of the two binaries written by
hand in their own schemas (BASE speaks `diffctx.impact.v1`, HEAD `v2`). Each fixture below is a false REGRESSION the
rc.2 run reported (T-31) and is red on the judge before the fix; the last block pins what must stay flagged.
"""

import sys
from pathlib import Path

import pytest
import yaml

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / ".github" / "scoreboard" / "hedge"))
import compare  # noqa: E402
import norm  # noqa: E402

CASES = ROOT / "tests" / "cases"


def case(rel):
    return yaml.safe_load((CASES / f"{rel}.yaml").read_text(encoding="utf-8"))


def v1_def(path, symbol, callers=(), kind="edited"):
    return {
        "path": path,
        "symbol": symbol,
        "kind": kind,
        "callers": [
            {"path": p, "symbol": s, "sites": [site], "evidence": ev, "relation": rel} for p, s, site, ev, rel in callers
        ],
    }


def v1(*defs):
    return {"schema": "diffctx.impact.v1", "changed": list(defs)}


def v2_def(path, symbol, rows=(), gaps=(), kind="edited", local_of=None):
    d = {
        "path": path,
        "symbol": symbol,
        "change": {"kind": kind},
        "rows": [
            {"path": p, "symbol": s, "sites": [site], "class": cls, "standing": standing} for p, s, site, cls, standing in rows
        ],
        "coverage": {"calls": {"complete": not gaps, "gaps": list(gaps)}, "reads": {"complete": True}},
    }
    if local_of:
        d["local_of"] = {"enclosing": local_of}
    return d


def v2(*defs):
    return {"schema": "diffctx.impact.v2", "definitions": list(defs)}


def gap(kind, *sites):
    return {"kind": kind, "sites": [{"path": p, "line": 1, "via": "call"} for p in sites]}


def undeclared(rel):
    """The case as a spec that declares no partial answer for any definition."""
    spec = case(rel)
    spec["expect"].pop("partial")
    return spec


def regressions(rel, base, head, spec=None):
    """The transitions the gate labels REGRESSION for one case (or the given spec), as (kind, direction, target)."""
    mode, lang, stem = rel.split("/")
    norms = {"BASE": norm.normalize(base), "HEAD": norm.normalize(head)}
    rows = compare.compare_case(spec or case(rel), lang, mode, stem, norms, "BASE", "HEAD", None, {})
    return sorted((r["kind"], r["direction"], r["target"]) for r in rows if r["label"] == "REGRESSION")


KOTLIN = "impact/kotlin/kotlin_callable_reference_is_a_use"
MATH, USER = "src/main/kotlin/p/Math.kt", "src/main/kotlin/p/User.kt"
KOTLIN_BASE = v1(v1_def(MATH, "double", [(USER, "all", 3, "resolved", "reference")]))


def kotlin_head(*gaps):
    return v2(v2_def(MATH, "double", [(USER, "all", 3, "reference", "resolved")], gaps))


def test_a_hedge_the_case_declares_under_partial_is_expected():
    assert regressions(KOTLIN, KOTLIN_BASE, kotlin_head(gap("passed_as_value", USER))) == []


def test_a_gap_kind_the_case_does_not_declare_stays_flagged():
    declared, other = kotlin_head(gap("passed_as_value", USER)), kotlin_head(gap("unaccounted", USER))
    assert regressions(KOTLIN, declared, other) == [("def:new-unknown", "hedge", f"{MATH}::double")]


RUST = "impact/rust/rust_cross_language_export_attribute_hedges_the_function"
RUST_FNS = ["wasm_only", "wasm_renamed", "py_only", "py_qualified", "napi_sum", "c_only", "add", "bump"]


def test_a_function_base_left_unlisted_and_head_hedges_as_declared_is_no_regression():
    base = {"schema": "diffctx.impact.v1", "changed": [], "untested_unlisted": [f"src/lib.rs::{n}" for n in RUST_FNS]}
    head = v2(*(v2_def("src/lib.rs", n, gaps=[gap("not_traced", "src/lib.rs")]) for n in RUST_FNS))
    assert regressions(RUST, base, head) == []


FIELD = "impact/python/py_removed_middle_field_with_a_typed_reader_is_named_as_removed"
READERS = [("pkg/reader.py", "typed", 5, "resolved", "reference"), ("pkg/reader.py", "untyped", 9, "candidate", "reference")]


def test_an_owner_qualified_definition_is_the_one_base_names_bare():
    base = v1(v1_def("pkg/model.py", "text", READERS, kind="removed"))
    head = v2(v2_def("pkg/model.py", "Item.text", [(p, s, n, "reference", st) for p, s, n, st, _ in READERS], kind="removed"))
    assert regressions(FIELD, base, head) == []


NESTED = "symbol/python/py_same_named_nested_functions_of_two_scopes_are_both_answered"
FIRST = ("main.py", "first", 4, "resolved", "call")
SECOND = ("main.py", "second", 10, "resolved", "reference")


def test_same_named_nested_definitions_join_whatever_order_the_binaries_list_them():
    base = v1(v1_def("main.py", "helper", [FIRST]), v1_def("main.py", "helper", [SECOND]))
    head = v2(
        v2_def("main.py", "helper", [(*SECOND[:3], "reference", "resolved")]),
        v2_def("main.py", "helper", [(*FIRST[:3], "call", "resolved")], local_of="main.py::first"),
    )
    assert regressions(NESTED, base, head) == []


def test_a_gap_on_a_site_the_same_answer_resolves_stays_flagged():
    base = v1(v1_def("main.py", "helper", [FIRST]), v1_def("main.py", "helper", [SECOND]))
    head = v2(
        v2_def("main.py", "helper", [(*SECOND[:3], "reference", "resolved")], [gap("unlanded", "main.py")]),
        v2_def("main.py", "helper", [(*FIRST[:3], "call", "resolved")], local_of="main.py::first"),
    )
    assert regressions(NESTED, base, head, undeclared(NESTED)) == [("def:coverage", "hedge", "main.py::helper")]


TS = "symbol/typescript/ts_object_literal_store_action_declared_in_an_interface_is_a_definition"
STORE, HOOK = "src/player/store.ts", "src/player/useLyricsFetch.ts"


def test_a_rowless_twin_whose_gap_site_is_the_from_of_the_cases_candidate_row_is_excused():
    name = "updateCurrentTrackLyrics"
    base = v1(v1_def(STORE, name, [(HOOK, "applySaved", 4, "candidate", "call")]), v1_def(STORE, name))
    head = v2(
        v2_def(STORE, name, [(HOOK, "applySaved", 4, "call", "candidate")], [gap("unlanded", HOOK)]),
        v2_def(STORE, name, gaps=[gap("unlanded", HOOK)]),
    )
    assert regressions(TS, base, head) == []


def test_a_gap_site_outside_the_cases_candidate_files_stays_flagged():
    name = "updateCurrentTrackLyrics"
    base = v1(v1_def(STORE, name, [(HOOK, "applySaved", 4, "candidate", "call")]))
    head = v2(
        v2_def(STORE, name, [(HOOK, "applySaved", 4, "call", "candidate")], [gap("unlanded", "src/other.ts")]),
    )
    assert regressions(TS, base, head) == [("def:coverage", "hedge", f"{STORE}::{name}")]


ERLANG = "symbol/other/erlang_symbol_type_alias_is_a_definition"
ERL_ROWS = [("shop.erl", "total", 6, "reference", "resolved"), ("cart.erl", "sum", 4, "reference", "candidate")]
ERL_BASE = v1(v1_def("shop.erl", "price", [(p, s, n, st, "reference") for p, s, n, _, st in ERL_ROWS]))


def test_a_textual_name_row_head_adds_is_no_regression():
    names = [("cart.erl", None, 4, "reference", "name"), ("shop.erl", None, 6, "reference", "name")]
    gaps = [gap("not_traced")]
    head = v2(v2_def("shop.erl", "price", [*ERL_ROWS, *names], gaps))
    assert regressions(ERLANG, ERL_BASE, head) == []


def test_a_resolved_row_lost_beside_a_textual_one_stays_flagged():
    rows = [("shop.erl", None, 6, "reference", "name"), ERL_ROWS[1]]
    head = v2(v2_def("shop.erl", "price", rows, [gap("not_traced")]))
    assert ("row", "lost", "shop.erl::price <- shop.erl::total") in regressions(ERLANG, ERL_BASE, head)


GO = "impact/go/go_function_after_a_stray_top_level_token_still_names_its_call"
GO_BASE = v1(v1_def("pricing/pricing.go", "Total", [("checkout/checkout.go", "Charge", 9, "resolved", "call")]))
GO_HEAD = v2(
    v2_def(
        "pricing/pricing.go",
        "Total",
        [("checkout/checkout.go", "Charge", 9, "call", "resolved")],
        [gap("unaccounted", "x.go")],
    )
)


def test_a_hedge_no_case_declares_stays_flagged():
    found = regressions(GO, GO_BASE, GO_HEAD, undeclared(GO))
    assert found == [("def:coverage", "hedge", "pricing/pricing.go::Total")]


def test_a_hedge_the_case_declares_is_no_regression():
    assert regressions(GO, GO_BASE, GO_HEAD) == []


@pytest.mark.parametrize("symbol", ["text", "Item.text"])
def test_a_removed_row_stays_flagged_under_either_spelling(symbol):
    base = v1(v1_def("pkg/model.py", "text", READERS, kind="removed"))
    head = v2(v2_def("pkg/model.py", symbol, [(*READERS[1][:3], "reference", "candidate")], kind="removed"))
    assert any(kind == "row" and direction == "lost" for kind, direction, _ in regressions(FIELD, base, head))
