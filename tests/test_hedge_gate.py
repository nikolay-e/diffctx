"""The scoreboard's hedge gate reads what a case declares, and still flags a real hedge lost.

The real `hedge_compare.py`/`judge.py`/`norm.py` over real corpus cases, with the answers of the two binaries written by
hand in their own schemas (BASE speaks `diffctx.impact.v1`, HEAD `v2`). Each fixture below is a false REGRESSION the
rc.2 run reported (T-31) and is red on the judge before the fix; the last block pins what must stay flagged.
"""

import sys
from pathlib import Path

import pytest
import yaml

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / ".github" / "scoreboard" / "hedge"))
import hedge_compare  # noqa: E402
import judge  # noqa: E402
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
    """The case as an exact spec that declares no partial answer for any definition."""
    spec = case(rel)
    spec["expect"].pop("partial")
    spec["expect"]["exact"] = True
    return spec


def regressions(rel, base, head, spec=None):
    """The transitions the gate labels REGRESSION for one case (or the given spec), as (kind, direction, target)."""
    mode, lang, stem = rel.split("/")
    norms = {"BASE": norm.normalize(base), "HEAD": norm.normalize(head)}
    rows = hedge_compare.compare_case(spec or case(rel), lang, mode, stem, norms, "BASE", "HEAD", None, {})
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


def judged_red(spec, doc):
    """Whether the port reads the case red on this v2 answer: what the case harness reads, the port reads too (fj#508)."""
    return judge.case_red(judge.Verdicts(spec, norm.normalize(doc)))


def path_spec(**relation):
    return {"mode": "impact", "expect": {"exact": True, "relations": [{"kind": "references_path", **relation}]}}


def listing(*items):
    return {"total": len(items), "items": list(items)}


def read_by_markup(**site):
    return {"path": "src/Base.astro", "target": "public/a.jpg", **site}


M_A = [
    pytest.param(
        "stale",
        {"stale": listing(read_by_markup(line=2))},
        {"from": "src/Base.astro", "to": "public/a.jpg", "resolution": "resolved", "site": 2},
        id="stale",
    ),
    pytest.param(
        "by_path",
        {"named": {"by_path": listing(read_by_markup(line=2))}},
        {"from": "src/Base.astro", "to": "public/a.jpg", "resolution": "resolved", "site": 2},
        id="named_by_path",
    ),
    pytest.param(
        "by_key",
        {"named": {"by_key": listing(read_by_markup(line=2, key="a"))}},
        {"from": "src/Base.astro", "to": "public/a.jpg", "resolution": "candidate", "site": 2},
        id="named_by_key",
    ),
]


@pytest.mark.parametrize(("_name", "parts", "want"), M_A)
def test_a_path_the_answer_names_is_the_relation_the_case_lists(_name, parts, want):
    """M-A: stale / named-by statements are relations to a path (engine.rs::extract); the port built none."""
    doc = {"schema": "diffctx.impact.v2", "definitions": [], **parts}
    assert not judged_red(path_spec(**want), doc)
    assert judged_red(path_spec(**{**want, "site": 3}), doc), "a line the answer does not state stays red"
    assert judged_red(path_spec(**{**want, "resolution": "unresolved"}), doc)


def test_a_collection_read_is_a_read_of_each_changed_file_under_its_directory():
    """M-A: `getCollection('p')` reads the changed files of content/p/; the port kept no line and no changed files."""
    spec = case("impact/web/web_astro_collection_entry_is_read_by_its_page")
    page = "src/pages/projects/[slug].astro"
    doc = {
        "schema": "diffctx.impact.v2",
        "definitions": [],
        "named": {"collections": listing({"path": page, "line": 3, "collection": "projects"})},
        "inventory": {"changed": listing("src/content/projects/a.md", "src/content/other/b.md")},
    }
    assert not judged_red(spec, doc)
    doc["inventory"]["changed"] = listing("src/content/other/b.md")
    assert judged_red(spec, doc), "no changed file under content/projects/: nothing was read"


def test_the_rows_that_spell_a_name_no_file_defines_are_candidates_for_that_name():
    """M-A: `spelled.rows` of a symbol query are Calls/Candidate relations to the queried name; the port dropped them."""
    spec = case("symbol/config/config_symbol_name_only_in_yaml_and_shell")
    rows = [{"path": "rules/alerts.yaml", "line": 5}, {"path": "scripts/backup.sh", "line": 2}]
    doc = {"schema": "diffctx.impact.v2", "symbol": "backup_last_success_seconds", "definitions": [], "spelled": {"rows": rows}}
    assert not judged_red(spec, doc)
    doc["spelled"] = {"rows": rows[:1]}
    assert judged_red(spec, doc), "a spelling the answer omits stays missing"


CPP = "impact/cpp/cpp_extern_c_function_is_reached_from_another_language"


def cpp_answer(lines):
    missed = [{"path": "src/bind.py", "lines": [line]} for line in lines]
    traced = {"calls": {"complete": False, "gaps": [{"kind": "not_traced"}]}, "reads": {"complete": True}}
    named = [
        {
            "path": "src/w.cpp",
            "symbol": name,
            "change": {"kind": "edited"},
            "missed_in": [m],
            "gaps": [{"kind": "not_traced"}],
            "coverage": traced,
        }
        for name, m in zip(("c_api_for_py", "c_block", "c_header"), missed, strict=True)
    ]
    return v2(*named, v2_def("src/w.cpp", "attributed"))


def test_a_file_the_answer_names_unresolved_is_a_relation_at_its_lines():
    """M-B: `missed_in` is {path, lines}, Calls/Unresolved with sites = lines; the port kept the path alone, so no site matched."""
    spec = case(CPP)
    assert not judged_red(spec, cpp_answer([4, 5, 6]))
    assert judged_red(spec, cpp_answer([4, 5, 7])), "a line the answer does not state stays red"


GH729 = "impact/java/gh729_untracked_test_calling_a_changed_method_is_analysed"


def untracked_test_answer(lines):
    total = v2_def("src/App.java", "total")
    total["also_changed"] = [{"path": "test/NewTest.java", "symbol": "more", "lines": lines}]
    return v2(total)


def test_a_user_the_range_changes_too_meets_a_want_no_row_meets():
    """M-C: `also_changed` (resolved) stands for the use the case names when no row does; the port ignored the key."""
    spec = case(GH729)
    assert not judged_red(spec, untracked_test_answer("4-6"))
    assert judged_red(spec, untracked_test_answer("8-9")), "a user whose lines miss the want's site stays red"


TS_FIELD = "impact/typescript/ts_class_field_typed_by_a_changed_alias_is_a_use_by_its_class"


def test_a_fields_type_use_is_met_by_the_row_of_the_class_that_holds_it():
    """M-D: the case names `Socket._transportsByName`, the answer lifts the use to `Socket` (Node::is_member_of)."""
    spec = case(TS_FIELD)
    alias = "src/socket.ts"
    held = v2(v2_def(alias, "TransportCtor", [(alias, "Socket", 6, "reference", "resolved")]))
    assert not judged_red(spec, held)
    other = v2(v2_def(alias, "TransportCtor", [(alias, "Other", 6, "reference", "resolved")]))
    assert judged_red(spec, other), "a row from a class that does not hold the field stays red"
    elsewhere = v2(v2_def(alias, "TransportCtor", [("src/other.ts", "Socket", 6, "reference", "resolved")]))
    assert judged_red(spec, elsewhere), "the owner must be in the field's own file"


def unknown_spec(**expect):
    return {"mode": "impact", "expect": {"exact": True, **expect}}


def test_an_unsearched_name_is_a_common_word_unknown():
    """M-E: the harness reads `name_unsearched` as `common_word`; the port kept the raw kind."""
    spec = case("impact/python/py_a_quoted_name_too_short_to_search_is_a_named_gap_not_an_absence")
    gaps = [{"kind": "not_traced"}, {"kind": "name_unsearched", "name": "go"}]
    assert not judged_red(spec, v2({**v2_def("svc.py", "go"), "gaps": gaps}))
    other = [{"kind": "not_traced"}, {"kind": "unlanded", "uses": 3}]
    assert judged_red(spec, v2({**v2_def("svc.py", "go"), "gaps": other})), "another class stays red"


def test_an_unaccounted_gap_is_no_unknown_and_an_omitted_cap_is_one():
    """M-E: `unknowns: {}` fails on what the cap sheds (class none), not on files the answer says it did not account for."""
    spec = unknown_spec(unknowns={})
    unaccounted = {**v2_def("a.py", "f"), "gaps": [{"kind": "unaccounted", "files": 1}]}
    assert not judged_red(spec, v2(unaccounted))
    assert judged_red(spec, v2({**v2_def("a.py", "f"), "gaps": [{"kind": "not_traced"}]})), "a named gap is an unknown"
    assert judged_red(spec, {**v2(unaccounted), "omitted": {"definitions": listing()}}), "a cap that sheds definitions is one"


def test_a_removed_public_api_contract_is_a_changed_definition():
    """M-F: the harness touches the contract of kind `removed_api`; the case lists the file it sits in under `changed`."""
    spec = case("impact/shell/shell_removed_function_is_not_called_by_a_word")
    answer = v2()
    assert judged_red(spec, answer), "without the contract the file is not named"
    assert not judged_red(spec, {**answer, "contracts": listing({"path": "bin/tool.sh", "kind": "removed_api"})})
    assert judged_red(spec, {**answer, "contracts": listing({"path": "bin/tool.sh", "kind": "changed_api"})})


def test_a_name_that_went_with_its_file_is_not_listed_as_removed():
    """fj#616: the harness reads `not_removed` against the removed definitions and the removed contracts."""
    spec = case("impact/shell/shell_deleted_script_nothing_sources_is_one_line")
    gone = {"path": "scratch/try.sh", "kind": "removed_api"}
    assert not judged_red(spec, {**v2(), "contracts": listing(gone)})
    assert judged_red(spec, {**v2(), "contracts": listing(gone, {**gone, "symbol": "report"})})


JAVA = "impact/java/java_private_method_called_by_reflection_is_not_denied"
LABELS = "src/main/java/shop/Labels.java"


def undisclosing(rel):
    spec = case(rel)
    spec["expect"].pop("discloses")
    spec["expect"]["exact"] = True
    return spec


def test_a_case_that_discloses_expects_the_gap_it_asks_for():
    """T1: `discloses: true` is met by a gap on the definition; the head adding one is no unexpected partial."""
    base = v1(v1_def(LABELS, "Labels.cleaned", [(LABELS, "Labels.of", 9, "resolved", "call")]))
    cleaned = {**v2_def(LABELS, "Labels.cleaned", [(LABELS, "Labels.of", 9, "call", "resolved")]), "gaps": [gap("unaccounted")]}
    assert regressions(JAVA, base, v2(cleaned)) == []
    assert regressions(JAVA, base, v2(cleaned), undisclosing(JAVA)) == [("def:coverage", "hedge", f"{LABELS}::Labels.cleaned")]


def test_the_disclosure_of_the_run_is_what_the_harness_counts():
    """T5: coverage-group gaps and a shed cap are no run disclosure; limits, unanalysed, withheld files and spelled rows are."""
    spec = unknown_spec(coverage={"a.py::f": {"calls": "complete"}})
    held = v2_def("a.py", "f")
    assert not judged_red(spec, v2(held))
    group_only = {"kind": "not_traced"}
    grouped = {**held, "coverage": {"calls": {"complete": False, "gaps": [group_only]}, "reads": {"complete": True}}}
    assert not judged_red(spec, v2(grouped)), "a gap only the coverage group states does not gap the definition"
    assert not judged_red(spec, {**v2(held), "omitted": {"definitions": listing()}}), "the cap is no disclosure of the run"
    for part in (
        {"coverage": {"limits": ["read_failed"]}},
        {"coverage": {"unanalysed": {"total": 1, "items": [{"path": "x.py", "reason": "outside_definitions"}]}}},
        {"inventory": {"withheld": 1}},
        {"spelled": {"rows": []}},
    ):
        assert judged_red(spec, {**v2(held), **part}), f"{part} makes the run partial"


def test_a_gap_only_a_coverage_group_states_is_no_unknown_and_no_disclosure():
    """T5: unknowns and `gapped` read definitions[].gaps only."""
    held = v2_def("a.py", "f", gaps=[gap("not_traced")])
    assert not judged_red(unknown_spec(unknowns={}), v2(held)), "the group's gap is no unknown"
    assert judged_red(unknown_spec(discloses=True), v2(held)), "and discloses nothing"
    assert not judged_red(unknown_spec(discloses=True), v2({**held, "gaps": [gap("not_traced")]}))


GO_SHAPE = "symbol/go/go_symbol_method_of_a_type_that_satisfies_the_interface_by_shape_is_a_candidate"
CLOCK, STRANGER = "a/a.go", "b/b.go"


def test_a_case_that_is_not_exact_gates_no_definition_it_does_not_declare_partial():
    """T2: the corpus gate reads a definition's gaps only for an exact case's subject or a declared partial."""
    held = [("a/a.go", "Tick", 9, "candidate", "call")]
    base = v1(v1_def(CLOCK, "Now", held), v1_def(STRANGER, "Now", held))
    head = v2(*(v2_def(p, "Now", [("a/a.go", "Tick", 9, "call", "candidate")], [gap("not_traced")]) for p in (CLOCK, STRANGER)))
    assert regressions(GO_SHAPE, base, head) == []
    exact = case(GO_SHAPE)
    exact["expect"]["exact"] = True
    assert regressions(GO_SHAPE, base, head, exact) == [("def:coverage", "hedge", f"{CLOCK}::Now")]


MRO = "symbol/python/py_symbol_method_of_a_class_ahead_of_the_base_in_a_subclass_mro_is_possibly_called"
RUN = ("a.py", "Base.run", 6)


def test_an_extra_row_of_a_named_caller_is_no_miss_when_another_row_of_it_meets_the_want():
    """T3: Base.find (resolved) and Sub.find (candidate) join under one key; the case names Base.run as the resolved caller."""
    base = v1(v1_def("a.py", "find", [(*RUN, "resolved", "call")]), v1_def("b.py", "Other.find"))
    other = v2_def("b.py", "Other.find", gaps=[gap("not_traced")])
    head = v2(
        v2_def("a.py", "Base.find", [(*RUN, "call", "resolved")]),
        v2_def("a.py", "Sub.find", [(*RUN, "call", "candidate")]),
        other,
    )
    assert regressions(MRO, base, head) == []
    lone = v2(v2_def("a.py", "Base.find"), v2_def("a.py", "Sub.find", [(*RUN, "call", "candidate")]), other)
    assert regressions(MRO, base, lone) == [("row", "hedge", "a.py::find <- a.py::Base.run")]


MOVED = "impact/python/py_field_moved_to_a_sibling_class_is_removed_from_the_first"
READ = ("page.py", "argument", 5)


def test_a_qualified_definition_joins_the_bare_one_base_names_even_when_head_names_both():
    """T4: HEAD names `Argument.help` and a bare `help` (the field it gained); BASE's one `help` holds the reader."""
    base = v1(v1_def("params.py", "help", [(*READ, "resolved", "reference")], kind="removed"))
    gained = v2_def("params.py", "help", gaps=[gap("unlanded", "page.py")])
    head = v2(v2_def("params.py", "Argument.help", [(*READ, "reference", "resolved")], kind="removed"), gained)
    assert regressions(MOVED, base, head) == []
    lost = v2(v2_def("params.py", "Argument.help", kind="removed"), gained)
    assert regressions(MOVED, base, lost) == [("row", "lost", "params.py::help <- page.py::argument")]


HELD = "impact/python/py_class_attribute_holding_a_changed_class_is_a_caller"
SHOP = "shop/highlight.py"


def unlisted_head(*symbols):
    nobody = listing(*({"path": SHOP, "symbol": s} for s in symbols))
    return {**v2(), "unlisted": {"no_caller": nobody}, "summary": {"bound": "model"}}


def test_a_qualified_unlisted_name_is_the_definition_base_names_bare():
    base = v1(v1_def(SHOP, "highlights"))
    assert regressions(HELD, base, unlisted_head("ReprHighlighter.highlights")) == []
    assert regressions(HELD, base, unlisted_head("ReprHighlighter.other")) == [("def:presence", "lost", f"{SHOP}::highlights")]


def test_a_name_that_fits_two_of_base_stays_unmatched_and_is_counted():
    base = v1(v1_def(SHOP, "A.highlights"), v1_def(SHOP, "B.highlights"))
    norms = {"BASE": norm.normalize(base), "HEAD": norm.normalize(v2(v2_def(SHOP, "highlights")))}
    rows = hedge_compare.compare_case(case(HELD), "python", "impact", "held", norms, "BASE", "HEAD", None, {})
    assert [r["target"] for r in rows if r["kind"] == "def:ambiguous"] == [f"{SHOP}::highlights"]
    assert sorted(r["target"] for r in rows if r["direction"] == "lost") == [f"{SHOP}::A.highlights", f"{SHOP}::B.highlights"]


SEARCHED = "symbol/typescript/ts_type_parameters_named_like_an_exported_type_are_not_reads_of_it"


def test_the_model_bound_is_no_hedge_where_the_case_expects_the_complete_search_the_answer_states():
    base = v1(v1_def("a/types.ts", "T"))
    head = {**v2(v2_def("a/types.ts", "T")), "summary": {"bound": "model"}}
    assert regressions(SEARCHED, base, head) == []
    gapped = {**v2(v2_def("a/types.ts", "T", gaps=[gap("not_traced")])), "summary": {"bound": "model"}}
    assert regressions(SEARCHED, base, gapped) == [("def:coverage", "hedge", "a/types.ts::T")]
    silent = case(SEARCHED)
    silent["expect"].pop("coverage")
    norms = {"BASE": norm.normalize(base), "HEAD": norm.normalize(head)}
    rows = hedge_compare.compare_case(silent, "typescript", "symbol", "silent", norms, "BASE", "HEAD", None, {})
    assert [(r["kind"], r["direction"]) for r in rows] == [("def:coverage", "hedge")], "a case that states no search keeps it"
