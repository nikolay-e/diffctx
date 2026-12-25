import json
from pathlib import Path

import report
from answer import V2
from changed import ChangedDefinition
from compare import (
    KIND_PRIORITY,
    absence_claims,
    compare,
    make_resolver,
    missing_definition,
    moved_payments,
    parse_answer,
    silent_loss,
    unlisted_named,
)
from model import MODULE, Definition, Relation

TARGET = Definition("shop/pricing.py", "function", "total", (), 1, 3, 0, 4, "()", "h", "s")


def caller_def(path, name, start, end):
    return Definition(path, "function", name, (), start, end, start - 1, 4, "()", name, name)


DEFS = {
    "shop/checkout.py": [caller_def("shop/checkout.py", "charge", 1, 3), caller_def("shop/checkout.py", "refund", 5, 8)],
    "shop/report.py": [caller_def("shop/report.py", "build", 1, 4)],
    "shop/pricing.py": [TARGET],
}
RESOLVE = make_resolver(lambda path: DEFS.get(path, []))


def answer(callers, **extra):
    entry = {"path": "shop/pricing.py", "symbol": "total", "lines": "1-3", "kind": "function", "callers": callers, **extra}
    return parse_answer({"changed": [entry]}, RESOLVE)


def caller(path, symbol, lines, **extra):
    return {"path": path, "symbol": symbol, "lines": lines, "weight": 1.0, "evidence": "resolved", **extra}


def relation(from_key, kind="calls", in_diff=False):
    return Relation(from_key, TARGET.key, kind, 2, in_diff=in_diff)


def test_exact_match_is_true_positive_and_extra_is_false_positive():
    found = answer([caller("shop/checkout.py", "charge", "1-3"), caller("shop/report.py", "build", "1-4")])

    cells, details = compare(TARGET, [relation("shop/checkout.py::charge")], found)

    assert len(cells) == 1
    calls = cells[0]
    assert (calls["truth"], calls["tp"], calls["fn"], calls["fp"], calls["fcn"]) == (1, 1, 0, 1, False)
    assert {d["verdict"] for d in details} == {"tp", "fp"}


def test_missing_caller_is_false_negative_and_empty_unexplained_answer_is_false_complete_negative():
    cells, _ = compare(TARGET, [relation("shop/checkout.py::charge")], answer([]))

    assert (cells[0]["fn"], cells[0]["fcn"], cells[0]["abstained"], cells[0]["reported"]) == (1, True, False, True)


def test_a_named_unknown_is_abstention_not_a_false_complete_negative():
    found = answer([], unresolved="`total` is ambiguous: 3 python definitions")

    cells, _ = compare(TARGET, [relation("shop/checkout.py::charge")], found)

    assert (cells[0]["fn"], cells[0]["fcn"], cells[0]["abstained"]) == (1, False, True)


def test_a_limit_or_an_unanalysed_file_is_abstention():
    limited = parse_answer({"changed": [], "limits": ["deadline"]}, RESOLVE)
    unanalysed = parse_answer({"changed": [], "unanalysed_files": [{"path": "shop/pricing.py"}]}, RESOLVE)

    for found in (limited, unanalysed):
        cells, _ = compare(TARGET, [relation("shop/checkout.py::charge")], found)
        assert (cells[0]["fcn"], cells[0]["abstained"]) == (False, True)


def test_candidates_are_weak_not_claims():
    found = answer(
        [
            caller("shop/checkout.py", "charge", "1-3", evidence="candidate"),
            caller("shop/report.py", "build", "1-4", evidence="name"),
        ]
    )

    cells, _ = compare(TARGET, [relation("shop/checkout.py::charge")], found)

    total = {k: sum(c[k] for c in cells) for k in ("tp", "tp_weak", "fp", "fp_weak", "fn")}
    assert total == {"tp": 0, "tp_weak": 1, "fp": 0, "fp_weak": 1, "fn": 0}


def test_relations_inside_the_diff_are_not_scored_either_way():
    found = answer([caller("shop/checkout.py", "charge", "1-3")])

    cells, details = compare(TARGET, [relation("shop/checkout.py::charge", in_diff=True)], found)

    assert cells == [] and details == []


def test_kind_mismatch_is_counted_not_failed():
    found = answer([caller("shop/checkout.py", "charge", "1-3", relation="reference")])

    cells, _ = compare(TARGET, [relation("shop/checkout.py::charge", "calls")], found)

    assert (cells[0]["tp"], cells[0]["kind_mismatches"]) == (1, 1)


def test_a_reexport_row_is_a_sure_answer_for_a_reexports_relation():
    row = {"path": "pkg/index.ts", "lines": "1-1", "weight": 1.0, "evidence": "reexport", "relation": "reexports"}
    found = answer([row])
    truth = [relation("pkg/index.ts::" + MODULE, "reexports")]

    cells, _ = compare(TARGET, truth, found)

    assert (cells[0]["kind"], cells[0]["tp"], cells[0]["tp_weak"], cells[0]["kind_mismatches"]) == ("reexports", 1, 0, 0)


def test_one_pair_with_several_kinds_is_scored_once_under_the_strongest():
    truth = [relation("shop/checkout.py::charge", "reads"), relation("shop/checkout.py::charge", "calls")]

    cells, _ = compare(TARGET, truth, answer([caller("shop/checkout.py", "charge", "1-3")]))

    assert [(c["kind"], c["truth"], c["tp"]) for c in cells] == [("calls", 1, 1)]


def test_resolver_picks_by_name_and_overlap_and_falls_back():
    twins = {"m.py": [caller_def("m.py", "run", 1, 4), caller_def("m.py", "run", 10, 14)]}
    resolve = make_resolver(lambda path: twins.get(path, []))

    assert resolve("m.py", "run", "11-13") == "m.py::run"
    assert resolve("m.py", None, None) == "m.py::<module>"
    assert resolve("n.py", "ghost", "1-2") == "n.py::ghost"


def test_a_symbol_the_cap_cut_or_shed_is_partial_and_an_uncapped_one_with_a_miss_is_not():
    truth = [relation("shop/checkout.py::charge"), relation("shop/report.py::build")]
    listed = [caller("shop/checkout.py", "charge", "1-3")]

    cut = answer(listed, callers_omitted=1)
    cells, _ = compare(TARGET, truth, cut)
    assert (cells[0]["tp"], cells[0]["fn"], cells[0]["fcn"], cells[0]["abstained"]) == (1, 1, False, True)

    cut_to_nothing = answer([], callers_omitted=2)
    cells, _ = compare(TARGET, truth, cut_to_nothing)
    assert (cells[0]["fn"], cells[0]["fcn"], cells[0]["abstained"]) == (2, False, True)

    stub = answer([], unresolved="omitted to fit the cap: callers not listed")
    cells, _ = compare(TARGET, truth, stub)
    assert (cells[0]["fn"], cells[0]["fcn"], cells[0]["abstained"]) == (2, False, True)

    uncapped = answer(listed)
    cells, _ = compare(TARGET, truth, uncapped)
    assert (cells[0]["tp"], cells[0]["fn"], cells[0]["abstained"]) == (1, 1, False)

    silent = answer([])
    cells, _ = compare(TARGET, truth, silent)
    assert (cells[0]["fn"], cells[0]["fcn"], cells[0]["abstained"]) == (2, True, False)


def test_definitions_shed_into_the_one_omitted_entry_are_partial_answers():
    data = {
        "changed": [
            {
                "path": "(changed definitions)",
                "kind": "omitted",
                "unresolved": "1 changed definition(s) omitted: the answer cap; --budget 300 shows them",
                "callers_omitted": 2,
                "omitted": [{"definition": "shop/checkout.py::charge", "callers_omitted": 2}],
            }
        ]
    }
    parsed = parse_answer(data, make_resolver(lambda _path: []))
    shed = parsed.targets["shop/checkout.py::charge"]
    assert (shed.callers_omitted, bool(shed.unresolved)) == (2, True)


def test_a_shed_definition_is_found_by_its_lines_and_unnamed_ones_make_a_missing_target_partial():
    twins = [caller_def("shop/pricing.py", "send", 1, 3), caller_def("shop/pricing.py", "send", 10, 14)]
    resolve = make_resolver(lambda path: twins if path == "shop/pricing.py" else [])
    data = {
        "changed": [
            {
                "path": "(changed definitions)",
                "kind": "omitted",
                "unresolved": "3 changed definition(s) omitted: the answer cap; --budget 300 shows them",
                "callers_omitted": 4,
                "omitted": [{"definition": "shop/pricing.py::send", "lines": "10-14", "callers_omitted": 4}],
            }
        ]
    }
    parsed = parse_answer(data, resolve)
    assert "shop/pricing.py::send" in parsed.targets
    assert parsed.unnamed_omitted == 2
    missing = Definition("shop/other.py", "function", "other", (), 1, 3, 0, 4, "()", "h", "s")
    cells, _ = compare(missing, [Relation("shop/checkout.py::charge", missing.key, "calls", 2)], parsed)
    assert (cells[0]["fcn"], cells[0]["abstained"]) == (False, True)


def test_a_role_or_layout_only_listing_is_no_absence_claim_and_a_constructor_is_judged_by_its_class():
    data = {
        "changed": [{"path": "shop/pricing.py", "symbol": "Cart", "lines": "1-3", "kind": "class", "callers": []}],
        "entry_unlisted": ['shop/checkout.py::charge (1-3) — run as a script (if __name__ == "__main__")'],
        "layout_only": ["shop/checkout.py::refund (5-8)"],
    }
    parsed = parse_answer(data, RESOLVE)
    for name in ("charge", "refund"):
        assert parsed.targets[f"shop/checkout.py::{name}"].unresolved
    init = Definition("shop/pricing.py", "function", "__init__", ("Cart",), 2, 3, 1, 4, "()", "h", "s")
    cells, _ = compare(init, [Relation("shop/report.py::build", init.key, "instantiates", 2)], parsed)
    assert (cells[0]["fn"], cells[0]["fcn"]) == (1, True)


def test_a_truncation_no_entry_owns_makes_every_target_a_partial_answer():
    # 1.20.0 reports the callers its cap dropped as one top-level count; no entry says which symbol lost them.
    truth = [relation("shop/checkout.py::charge"), relation("shop/report.py::build")]
    entry = {"path": "shop/pricing.py", "symbol": "total", "lines": "1-3", "kind": "function", "callers": []}
    capped = parse_answer({"changed": [entry], "truncated": 5}, RESOLVE)

    cells, _ = compare(TARGET, truth, capped)

    assert (cells[0]["fn"], cells[0]["fcn"], cells[0]["abstained"]) == (2, False, True)
    # a target the answer does not list at all is partial too
    elsewhere = Definition("shop/other.py", "function", "other", (), 1, 3, 0, 4, "()", "o", "o")
    cells, _ = compare(elsewhere, [Relation("shop/report.py::build", elsewhere.key, "calls", 2)], capped)
    assert (cells[0]["fcn"], cells[0]["abstained"]) == (False, True)


def test_a_truncation_a_symbol_owns_marks_only_that_symbol_and_no_truncation_marks_none():
    truth = [relation("shop/checkout.py::charge")]
    entry = {"path": "shop/pricing.py", "symbol": "total", "lines": "1-3", "kind": "function", "callers": []}
    other = Definition("shop/other.py", "function", "other", (), 1, 3, 0, 4, "()", "o", "o")
    other_truth = [Relation("shop/report.py::build", other.key, "calls", 2)]
    other_entry = {
        "path": "shop/other.py",
        "symbol": "other",
        "lines": "1-3",
        "kind": "function",
        "callers": [caller("shop/report.py", "build", "1-4")],
    }
    resolve = make_resolver(lambda path: {**DEFS, "shop/other.py": [other]}.get(path, []))

    owned = parse_answer({"changed": [{**entry, "callers_omitted": 1}, other_entry], "truncated": 1}, resolve)
    whole = parse_answer({"changed": [entry]}, RESOLVE)

    assert compare(TARGET, truth, owned)[0][0]["abstained"] is True
    assert compare(other, other_truth, owned)[0][0]["abstained"] is False
    assert compare(TARGET, truth, whole)[0][0]["fcn"] is True


def test_a_type_use_and_an_import_are_scored_under_their_own_kind_not_as_reads():
    truth = [relation("shop/checkout.py::charge", "type_use"), relation("shop/report.py::build", "imports")]

    cells, details = compare(TARGET, truth, answer([caller("shop/checkout.py", "charge", "1-3")]))

    assert {(c["kind"], c["truth"], c["tp"], c["fn"]) for c in cells} == {("type_use", 1, 1, 0), ("imports", 1, 0, 1)}
    assert {d["kind"] for d in details} == {"type_use", "imports"}


def test_an_engine_call_row_on_a_class_target_is_scored_as_an_instantiation():
    shop = Definition("shop/pricing.py", "class", "Shop", (), 1, 3, 0, 6, "()", "h", "s")
    wrong = answer([caller("shop/report.py", "build", "1-4", relation="call")])
    wrong.targets[shop.key] = wrong.targets.pop(TARGET.key)

    cells, details = compare(shop, [], wrong)

    assert [(c["kind"], c["fp"]) for c in cells] == [("instantiates", 1)]
    assert details[0]["moved"] == ["R10"]
    plain = answer([caller("shop/report.py", "build", "1-4", relation="call")])
    assert [(c["kind"], c["fp"]) for c in compare(TARGET, [], plain)[0]] == [("calls", 1)]


def test_a_constructor_is_scored_under_its_class_whichever_the_language_names_it():
    errors = "source/errors.ts"
    cls = Definition(errors, "class", "RequestError", (), 1, 20, 0, 6, "()", "c", "c")
    ctor = Definition(errors, "method", "constructor", ("RequestError",), 3, 8, 2, 2, "()", "k", "k")
    caller_def = Definition("source/index.ts", "function", "fail", (), 1, 4, 0, 9, "()", "f", "f")
    resolve = make_resolver(lambda path: {errors: [cls, ctor], "source/index.ts": [caller_def]}.get(path, []))
    entry = {"path": errors, "symbol": "RequestError", "lines": "1-20", "kind": "class", "callers": []}
    entry["callers"] = [{"path": "source/index.ts", "symbol": "fail", "lines": "1-4", "weight": 1.0, "evidence": "resolved"}]
    reported = parse_answer({"changed": [entry]}, resolve)
    truth = [Relation(caller_def.key, ctor.key, "instantiates", 2)]

    cells, _ = compare(ctor, truth, reported)

    assert [(c["kind"], c["truth"], c["tp"], c["fn"], c["fcn"]) for c in cells] == [("instantiates", 1, 1, 0, False)]


def test_a_use_the_engine_lists_as_also_changed_counts_as_the_relation():
    truth = [relation("shop/checkout.py::charge")]
    entry = {
        "path": "shop/pricing.py",
        "symbol": "total",
        "lines": "1-3",
        "kind": "function",
        "callers": [],
        "also_changed": ["shop/checkout.py::charge (1-3)", "shop/report.py::build[7] (1-4)"],
    }
    listed = parse_answer({"changed": [entry]}, RESOLVE)

    cells, details = compare(TARGET, truth, listed)

    assert [(c["kind"], c["tp"], c["fp"], c["fcn"], c["kind_mismatches"]) for c in cells] == [
        ("calls", 1, 0, False, 0),
        ("reads", 0, 1, False, 0),
    ]
    assert {d["verdict"]: d["moved"] for d in details} == {"tp": [], "fp": ["R14"]}
    silent = answer([])
    assert compare(TARGET, truth, silent)[0][0]["fn"] == 1


def test_an_entry_or_a_truncation_disclosed_with_nothing_listed_is_an_abstention_not_a_false_complete_negative():
    truth = [relation("shop/checkout.py::charge")]
    entry = {"path": "shop/pricing.py", "symbol": "total", "lines": "1-3", "kind": "function", "callers": []}
    entered = parse_answer({"changed": [{**entry, "entry": 'run as a script (if __name__ == "__main__")'}]}, RESOLVE)
    cut = parse_answer({"changed": [entry], "truncated": 4}, RESOLVE)
    cut_elsewhere = parse_answer({"changed": [{**entry, "callers_omitted": 1}], "truncated": 1}, RESOLVE)

    for disclosed in (entered, cut, cut_elsewhere):
        cells, _ = compare(TARGET, truth, disclosed)
        assert (cells[0]["fn"], cells[0]["fcn"], cells[0]["abstained"]) == (1, False, True)


def test_a_row_that_states_its_kind_is_scored_under_it_and_a_wrong_kind_is_counted():
    truth = [relation("shop/checkout.py::charge", "type_use")]
    stated = answer(
        [
            caller("shop/checkout.py", "charge", "1-3", relation="reference", kind="calls"),
            caller("shop/report.py", "build", "1-4", relation="reference", kind="type_use"),
        ]
    )

    cells, details = compare(TARGET, truth, stated)

    assert {(c["kind"], c["tp"], c["fp"], c["kind_mismatches"]) for c in cells} == {("type_use", 1, 1, 1)}
    assert {d["kind"] for d in details} == {"type_use"}
    unstated = answer([caller("shop/report.py", "build", "1-4", relation="reference")])
    assert [c["kind"] for c in compare(TARGET, [], unstated)[0]] == ["reads"]


def test_a_truth_pair_the_folding_table_folds_is_not_an_affected_one_and_recall_is_taken_over_the_affected():
    folded = Relation("shop/checkout.py::charge", TARGET.key, "calls", 2, rule="no-code-change")
    affected = Relation("shop/report.py::build", TARGET.key, "calls", 3)

    cells, details = compare(TARGET, [folded, affected], answer([caller("shop/report.py", "build", "1-4")]))

    [cell] = cells
    assert (cell["truth"], cell["tp"], cell["truth_affected"], cell["tp_affected"]) == (2, 1, 1, 1)
    assert {d["from"]: (d["affected"], d["rule"]) for d in details} == {
        "shop/checkout.py::charge": (False, "no-code-change"),
        "shop/report.py::build": (True, None),
    }
    listed = answer([caller("shop/checkout.py", "charge", "1-3")])
    [only] = compare(TARGET, [folded, affected], listed)[0]
    assert (only["tp"], only["tp_affected"], only["truth_affected"]) == (1, 0, 1)


def test_a_truth_pair_the_engine_folded_and_the_oracle_says_is_affected_is_a_false_fold():
    affected = Relation("shop/checkout.py::charge", TARGET.key, "calls", 2)
    unaffected = Relation("shop/report.py::build", TARGET.key, "calls", 3, rule="no-code-change")
    rows = [
        caller("shop/checkout.py", "charge", "1-3", folded_by="no-code-change"),
        caller("shop/report.py", "build", "1-4", folded_by="no-code-change"),
    ]

    cells, details = compare(TARGET, [affected, unaffected], answer(rows))

    [cell] = cells
    assert (cell["tp"], cell["folded"], cell["false_fold"], cell["tp_affected"]) == (2, 2, 1, 0)
    assert {d["from"]: (d["folded_by"], d["false_fold"]) for d in details} == {
        "shop/checkout.py::charge": ("no-code-change", True),
        "shop/report.py::build": ("no-code-change", False),
    }
    listed = answer([caller("shop/checkout.py", "charge", "1-3")])
    [plain] = compare(TARGET, [affected], listed)[0]
    assert (plain["folded"], plain["false_fold"], plain["tp_affected"]) == (0, 0, 1)


def test_silence_about_relations_the_change_cannot_reach_is_no_false_complete_negative():
    imported = Relation("shop/__init__.py::<module>", TARGET.key, "imports", 12, rule="imports-a-body")
    called = Relation("shop/checkout.py::charge", TARGET.key, "calls", 2)

    [only_import] = compare(TARGET, [imported], answer([]))[0]
    cells = {c["kind"]: c for c in compare(TARGET, [imported, called], answer([]))[0]}

    assert (only_import["truth"], only_import["truth_affected"], only_import["fcn"]) == (1, 0, False)
    assert (cells["imports"]["fcn"], cells["calls"]["fcn"]) == (False, True)


def test_an_also_changed_entry_spelled_path_and_lines_names_the_definition_that_holds_them():
    truth = [relation("shop/checkout.py::charge"), relation("shop/report.py::build")]
    entry = {
        "path": "shop/pricing.py",
        "symbol": "total",
        "lines": "1-3",
        "kind": "function",
        "callers": [],
        "also_changed": ["shop/checkout.py:1-3", "shop/report.py:2", "shop/elsewhere.py:5-9"],
    }
    listed = parse_answer({"changed": [entry]}, RESOLVE)

    cells, details = compare(TARGET, truth, listed)

    assert {(d["from"], d["verdict"]) for d in details} == {
        ("shop/checkout.py::charge", "tp"),
        ("shop/report.py::build", "tp"),
        ("shop/elsewhere.py::<module>", "fp"),
    }
    assert [c["fcn"] for c in cells] == [False, False]


def test_a_candidate_folded_as_an_untyped_receiver_claims_nothing_so_it_is_no_false_fold():
    affected = Relation("shop/checkout.py::charge", TARGET.key, "calls", 2)
    rows = [caller("shop/checkout.py", "charge", "1-3", evidence="candidate", folded_by="untyped-receiver")]

    [cell], [detail] = compare(TARGET, [affected], answer(rows))

    assert (cell["folded"], cell["false_fold"], cell["tp_weak"]) == (1, 0, 1)
    assert detail["false_fold"] is False


def test_a_pair_is_folded_only_when_every_row_the_answer_has_for_it_is():
    reads = Relation("shop/checkout.py::charge", TARGET.key, "reads", 9)
    exported = Relation("shop/checkout.py::charge", TARGET.key, "reexports", 2)
    folded_first = [
        caller("shop/checkout.py", "charge", "1-3", relation="reexports", folded_by="imports-a-body"),
        caller("shop/checkout.py", "charge", "1-3", relation="reference"),
    ]

    [cell], [detail] = compare(TARGET, [reads, exported], answer(folded_first))
    only_folded = answer([folded_first[0], {**folded_first[0], "relation": "reexports"}])
    [whole], [row] = compare(TARGET, [exported], only_folded)

    assert (cell["folded"], cell["false_fold"], detail["folded_by"]) == (0, 0, None)  # a listed row answers for the pair
    assert (whole["folded"], row["folded_by"]) == (1, "imports-a-body")  # every row folded: the pair is


def test_an_answer_with_no_entry_for_the_target_claims_no_absence():
    found_nothing = parse_answer(
        {"schema": "diffctx.impact.v1", "changed": [], "symbol": "total", "symbol_named": {"files": 1, "rows": []}}, RESOLVE
    )
    other_entry = parse_answer(
        {"changed": [{"path": "shop/checkout.py", "symbol": "charge", "lines": "1-3", "kind": "function", "callers": []}]},
        RESOLVE,
    )

    for found in (found_nothing, other_entry):
        cells, _ = compare(TARGET, [relation("shop/checkout.py::charge")], found)
        assert (cells[0]["fn"], cells[0]["fcn"], cells[0]["abstained"], cells[0]["reported"]) == (1, False, False, False)


def test_same_named_overloads_are_scored_apart_by_their_spans():
    first = Definition("shop/pricing.py", "method", "total", ("Cart",), 1, 3, 0, 4, "(int)", "h1", "s1", overloaded=True)
    second = Definition("shop/pricing.py", "method", "total", ("Cart",), 5, 8, 4, 4, "(str)", "h2", "s2", overloaded=True)
    defs = {
        "shop/checkout.py": [caller_def("shop/checkout.py", "charge", 1, 3), caller_def("shop/checkout.py", "refund", 5, 8)],
        "shop/pricing.py": [first, second],
    }
    resolve = make_resolver(lambda path: defs.get(path, []))
    charges = [caller("shop/checkout.py", "charge", "1-3")]
    refunds = [caller("shop/checkout.py", "refund", "5-8")]
    entries = [
        {"path": "shop/pricing.py", "symbol": "Cart.total", "lines": "1-3", "kind": "method", "callers": charges},
        {"path": "shop/pricing.py", "symbol": "Cart.total", "lines": "5-8", "kind": "method", "callers": refunds},
    ]
    found = parse_answer({"changed": entries}, resolve)

    assert first.key != second.key
    for target, user, site in ((first, "charge", 2), (second, "refund", 6)):
        cells, _ = compare(target, [Relation(f"shop/checkout.py::{user}", target.key, "calls", site)], found)
        assert (cells[0]["truth"], cells[0]["tp"], cells[0]["fp"], cells[0]["fn"]) == (1, 1, 0, 0)


def test_a_complete_answer_that_lists_one_of_two_truth_callers_is_an_incomplete_complete_and_no_false_complete_negative():
    truth = [relation("shop/checkout.py::charge"), relation("shop/report.py::build")]

    [cell], details = compare(TARGET, truth, answer([caller("shop/checkout.py", "charge", "1-3")]))

    assert (cell["tp"], cell["fn"], cell["incomplete_complete"], cell["fcn"], cell["listed"]) == (1, 1, 1, False, True)
    assert {d["from"]: d["incomplete_complete"] for d in details} == {
        "shop/checkout.py::charge": False,
        "shop/report.py::build": True,
    }


def test_a_candidate_is_a_truth_site_the_answer_lists_so_it_is_no_incomplete_complete():
    truth = [relation("shop/checkout.py::charge")]

    [cell], _ = compare(TARGET, truth, answer([caller("shop/checkout.py", "charge", "1-3", evidence="candidate")]))

    assert (cell["tp_weak"], cell["fn"], cell["incomplete_complete"]) == (1, 0, 0)


def test_a_false_complete_negative_is_the_incomplete_complete_where_the_answer_lists_no_caller_at_all():
    truth = [relation("shop/checkout.py::charge"), relation("shop/report.py::build")]

    [cell], details = compare(TARGET, truth, answer([]))

    assert (cell["fn"], cell["incomplete_complete"], cell["fcn"], cell["listed"]) == (2, 2, True, False)
    assert all(d["incomplete_complete"] for d in details)


def test_no_incomplete_complete_where_the_answer_abstains_has_no_entry_or_the_change_cannot_reach_the_site():
    reach = relation("shop/checkout.py::charge")
    folded = Relation("shop/report.py::build", TARGET.key, "calls", 3, rule="no-code-change")
    abstaining = answer([], unresolved="`total` is ambiguous: 3 python definitions")
    elsewhere = parse_answer(
        {"changed": [{"path": "shop/checkout.py", "symbol": "charge", "lines": "1-3", "kind": "function", "callers": []}]},
        RESOLVE,
    )

    for found in (abstaining, elsewhere):
        [cell], _ = compare(TARGET, [reach], found)
        assert (cell["fn"], cell["incomplete_complete"], cell["fcn"]) == (1, 0, False)
    [cell], _ = compare(TARGET, [folded], answer([]))
    assert (cell["fn"], cell["incomplete_complete"]) == (1, 0)


DEFS_OF_CHECKOUT = DEFS["shop/checkout.py"]


def test_a_changed_definition_the_answer_has_no_record_of_is_missing_and_the_record_names_what_classifies_it():
    elsewhere = parse_answer(
        {"changed": [{"path": "shop/checkout.py", "symbol": "charge", "lines": "1-3", "kind": "function", "callers": []}]},
        RESOLVE,
    )
    nothing = parse_answer({"changed": []}, RESOLVE)

    assert missing_definition(TARGET, nothing) == {
        "target": TARGET.key, "path": "shop/pricing.py", "entries": 0, "entries_in_file": [], "entries_named_alike": [],
        "answer_empty": False, "limits": 0,
    }  # fmt: skip
    assert missing_definition(TARGET, elsewhere)["entries"] == 1
    assert missing_definition(TARGET, elsewhere)["entries_in_file"] == []


def test_an_entry_under_another_key_of_the_same_file_or_name_is_the_candidate_of_an_identity_mismatch():
    renamed = Definition("shop/pricing.py", "function", "total", ("Cart",), 5, 9, 4, 4, "()", "h", "s")
    moved = Definition("shop/totals.py", "function", "total", (), 1, 3, 0, 4, "()", "h", "s")
    defs = {**DEFS, "shop/pricing.py": [TARGET, renamed], "shop/totals.py": [moved]}
    resolve = make_resolver(lambda path: defs.get(path, []))
    entries = [
        {"path": "shop/pricing.py", "symbol": "Cart.total", "lines": "5-9", "kind": "function", "callers": []},
        {"path": "shop/totals.py", "symbol": "total", "lines": "1-3", "kind": "function", "callers": []},
    ]

    lost = missing_definition(TARGET, parse_answer({"changed": entries}, resolve))

    assert lost["entries_in_file"] == ["shop/pricing.py::Cart.total"]
    assert lost["entries_named_alike"] == ["shop/pricing.py::Cart.total", "shop/totals.py::total"]


def test_no_definition_is_missing_where_the_answer_has_an_entry_a_fold_row_for_it_or_names_the_file_unanalysed():
    constructor = Definition("shop/pricing.py", "function", "__init__", ("Cart",), 5, 9, 4, 4, "()", "h", "s")
    cart = {"path": "shop/pricing.py", "symbol": "Cart", "lines": "4-9", "kind": "class", "callers": []}
    unanalysed = parse_answer({"changed": [], "unanalysed_files": [{"path": "shop/pricing.py"}]}, RESOLVE)
    defs = {**DEFS, "shop/pricing.py": [TARGET, constructor, caller_def("shop/pricing.py", "Cart", 4, 9)]}
    folded = parse_answer(
        {
            "changed": [
                entry_of(
                    "shop/checkout.py", "charge", "1-3", [caller("shop/pricing.py", "total", "1-3", folded_by="no-code-change")]
                )
            ]
        },
        RESOLVE,
    )

    assert missing_definition(TARGET, answer([])) is None
    assert (
        missing_definition(constructor, parse_answer({"changed": [cart]}, make_resolver(lambda path: defs.get(path, [])))) is None
    )
    assert missing_definition(TARGET, unanalysed) is None
    assert missing_definition(TARGET, folded) is None  # the answer lists it as a row it folds: named, not lost


def test_a_definition_in_a_row_the_answer_does_not_fold_is_still_missing_from_it():
    listed = parse_answer(
        {"changed": [entry_of("shop/checkout.py", "charge", "1-3", [caller("shop/pricing.py", "total", "1-3")])]}, RESOLVE
    )

    assert missing_definition(TARGET, listed) is not None


def entry_of(path, symbol, lines, callers):
    return {"path": path, "symbol": symbol, "lines": lines, "kind": "function", "callers": callers}


def test_one_definition_shed_without_a_name_no_longer_hides_the_others_the_answer_lost():
    lost = [missing_definition(d, parse_answer({"changed": []}, RESOLVE)) for d in (TARGET, *DEFS_OF_CHECKOUT)]
    assert all(lost)
    shed = parse_answer({"changed": []}, RESOLVE)
    shed.unnamed_omitted = 1

    row = silent_loss(lost, shed)

    assert (row["missing"], row["unnamed_omitted"], row["covered_by_count"], row["silent"]) == (3, 1, 1, 2)
    assert row["unverified"] == ["count_only_cover"]
    assert [d["target"] for d in row["definitions"]] == [d.key for d in (TARGET, *DEFS_OF_CHECKOUT)]  # every one listed


def test_silent_loss_is_never_negative_and_an_answer_missing_nothing_has_none():
    lost = [missing_definition(TARGET, parse_answer({"changed": []}, RESOLVE))]
    shed = parse_answer({"changed": []}, RESOLVE)
    shed.unnamed_omitted = 5

    assert silent_loss(lost, shed)["silent"] == 0 and silent_loss(lost, shed)["definitions"] == lost
    assert silent_loss([], shed) == {
        "missing": 0, "unnamed_omitted": 5, "covered_by_count": 0, "silent": 0, "unnamed_by_set": {},
        "omitted_definitions": [], "duplicate_named": [], "cap_hit": True, "unverified": [], "definitions": [],
    }  # fmt: skip


def _shed_answer(items, total, definitions=()):
    """A default-budget answer that lists `definitions` and says the cap shed `total` more, naming `items` of them."""
    refs = [{"def": {"path": "shop/checkout.py", "symbol": name, "lines": lines}, "shed": {}} for name, lines in items]
    return _v2(definitions, omitted={"definitions": {"total": total, "items": refs}})


def test_a_default_answer_showing_a_and_reporting_two_omissions_covers_two_missing_by_count_and_is_unverified():
    """R87 §4: `{A,B,C}` with no omissions in the large answer, `{A}` and two anonymous omissions in the default one."""
    lost = [missing_definition(d, parse_answer(_v2(), RESOLVE)) for d in DEFS["shop/checkout.py"]]
    narrow = parse_answer(_shed_answer([], 2), RESOLVE)

    row = silent_loss(lost, narrow)

    assert (row["missing"], row["covered_by_count"], row["silent"], row["cap_hit"]) == (2, 2, 0, True)
    assert row["unverified"] == ["count_only_cover"]  # the count cannot say that the two are B and C
    assert silent_loss(lost[:1], narrow)["covered_by_count"] == 1  # never more than what is missing


def test_a_name_listed_twice_among_the_shed_ones_is_one_input_counted_twice_and_the_third_is_still_lost():
    """B listed twice with a total of 2 and C lost: B is named, C is silent, and the row says the count cannot be trusted."""
    charge, refund = DEFS["shop/checkout.py"]
    twice = _shed_answer([("charge", "1-3"), ("charge", "1-3")], 2)
    answered = parse_answer(twice, RESOLVE)

    lost = [r for d in (charge, refund) if (r := missing_definition(d, answered))]
    row = silent_loss(lost, answered)

    assert [d["target"] for d in lost] == [refund.key]
    assert (row["silent"], row["covered_by_count"], row["duplicate_named"]) == (1, 0, [charge.key])
    assert row["omitted_definitions"] == [charge.key, charge.key] and row["unverified"] == ["duplicate named omitted items"]
    once = silent_loss(lost, parse_answer(_shed_answer([("charge", "1-3")], 2), RESOLVE))
    assert (once["silent"], once["covered_by_count"], once["duplicate_named"]) == (0, 1, [])


def test_two_definitions_of_one_name_at_different_lines_are_two_items_not_one_listed_twice():
    apart = parse_answer(_shed_answer([("charge", "1-3"), ("charge", "20-22")], 2), RESOLVE)

    assert apart.duplicate_named == [] and silent_loss([], apart)["unverified"] == []


def test_a_count_only_cover_reaches_the_report_as_one_reason_under_one_name():
    lost = [missing_definition(d, parse_answer(_v2(), RESOLVE)) for d in DEFS["shop/checkout.py"]]
    row = silent_loss(lost, parse_answer(_shed_answer([], 2), RESOLVE))

    found = report.silent_loss_report([{**row, "language": "python", "mode": "impact", "repo": "shop", "commit": "c"}])

    assert found["unverified"] == {report.COUNT_ONLY_COVER: 1}


def test_the_remainder_of_each_listing_is_kept_by_listing_and_never_summed_into_another_set():
    data = {
        "schema": V2,
        "definitions": [],
        "omitted": {"definitions": {"total": 4, "items": [{"def": {"path": "shop/checkout.py", "symbol": "charge", "lines": "1-3"}}]}},
        "unlisted": {"no_caller": {"total": 2, "items": []}, "called_in_diff": {"total": 1, "items": [{"path": "shop/report.py", "lines": "1-4"}]}},
    }  # fmt: skip

    counted = parse_answer(data, RESOLVE)

    assert counted.unnamed_by_set == {"no_caller": 2, "omitted": 3}  # a listing whose items are all shown leaves nothing
    assert silent_loss([], counted)["unnamed_by_set"] == counted.unnamed_by_set
    assert silent_loss([], parse_answer(_v2(), RESOLVE))["unnamed_by_set"] == {}  # another answer carries none of them over


def test_an_answer_that_cannot_be_read_says_nothing_so_its_definitions_are_unknown_not_lost():
    lost = [missing_definition(d, parse_answer({"schema": V2}, RESOLVE)) for d in DEFS["shop/checkout.py"]]
    cut = parse_answer({"schema": V2, "definitions": [], "unlisted": {"no_caller": {"items": []}}}, RESOLVE)

    for answered in (parse_answer({"schema": V2}, RESOLVE), cut):
        row = silent_loss(lost, answered)
        assert (row["missing"], row["silent"], row["covered_by_count"]) == (2, 0, 0)
        assert row["unverified"][0].startswith("unreadable answer: ")
    assert "no `definitions` list" in silent_loss(lost, parse_answer({"schema": V2}, RESOLVE))["unverified"][0]
    assert "no_caller" in silent_loss(lost, cut)["unverified"][0]
    assert silent_loss(lost, parse_answer(_v2(), RESOLVE))["unverified"] == []  # an empty list is an answer


def test_an_answer_that_lost_nothing_is_not_unverified_and_one_that_hit_no_cap_is_not_capped():
    whole = parse_answer(_v2(), RESOLVE)

    assert (silent_loss([], whole)["cap_hit"], silent_loss([], whole)["unverified"], silent_loss([], whole)["silent"]) == (
        False,
        [],
        0,
    )


CLICK_ANSWER = json.loads((Path(__file__).parent / "fixtures" / "impact_unlisted_click.json").read_text())


def _click_definition(path, container, name, start, end, kind="function"):
    return Definition(path, kind, name, container, start, end, start - 1, 4, "()", name, name)


def test_a_definition_the_answer_files_in_an_unlisted_list_is_named_and_one_it_never_mentions_is_lost():
    """click b90faad1: the answer files three helpers under `called_in_diff` and says nothing of a test module's constant."""
    core, tests = "src/click/core.py", "tests/test_arguments.py"
    filed = [
        _click_definition(core, (), "_outside_click_stacklevel", 108, 125),
        _click_definition(core, ("Parameter",), "_check_name_is_usable", 2482, 2517),
        _click_definition(core, ("Option",), "_check_name_is_normalized", 3335, 3353),
    ]
    lost = _click_definition(tests, (), "PARAM_KINDS", 10, 20, "variable")
    defs = {core: [*filed, _click_definition(core, ("Argument",), "_parse_decls", 3355, 3420)], tests: [lost]}
    resolve = make_resolver(lambda path: defs.get(path, []))
    answered = parse_answer(CLICK_ANSWER, resolve)
    named = unlisted_named(CLICK_ANSWER, resolve)

    assert all(missing_definition(d, answered) for d in filed)  # an answer read without its unlisted lists loses them
    assert [missing_definition(d, answered, named) for d in filed] == [None, None, None]
    assert missing_definition(lost, answered, named)["target"] == f"{tests}::PARAM_KINDS"
    assert silent_loss([missing_definition(lost, answered, named)], answered)["silent"] == 1


def _layout_only_answer(total):
    kept = {"path": "shop/report.py", "lines": "1-4"}
    return {"schema": V2, "definitions": [], "unlisted": {"layout_only": {"total": total, "items": [kept]}}}


def test_a_layout_only_list_a_cap_trimmed_counts_its_remainder_as_named_nowhere_not_as_silent():
    resolve = make_resolver(lambda path: DEFS.get(path, []))
    nothing = parse_answer({"schema": V2}, resolve)
    lost = [missing_definition(d, nothing) for d in (TARGET, *DEFS["shop/checkout.py"])][:2]
    assert all(lost)

    trimmed = parse_answer(_layout_only_answer(3), resolve)
    whole = parse_answer(_layout_only_answer(1), resolve)

    assert (trimmed.unnamed_omitted, silent_loss(lost, trimmed)["silent"]) == (2, 0)
    assert (whole.unnamed_omitted, silent_loss(lost, whole)["silent"]) == (0, 2)


def test_every_unlisted_definition_list_adds_its_remainder_to_the_omitted_one():
    resolve = make_resolver(lambda path: DEFS.get(path, []))
    data = {
        "schema": V2,
        "definitions": [],
        "omitted": {"definitions": {"total": 2, "items": []}},
        "unlisted": {
            "no_caller": {"total": 3, "items": [{"path": "shop/pricing.py", "symbol": "total", "lines": "1-3"}]},
            "layout_only": {"total": 2, "items": []},
        },
    }

    counted = parse_answer(data, resolve)
    assert counted.unnamed_omitted == 2 + 2 + 2
    assert counted.unnamed_by_set == {"layout_only": 2, "no_caller": 2, "omitted": 2}  # each remainder stays with its listing
    assert parse_answer({"changed": [], "layout_only_omitted": 4}, resolve).unnamed_omitted == 4


def test_every_unlisted_list_names_its_items_whether_a_reference_or_one_under_def():
    resolve = make_resolver(lambda path: DEFS.get(path, []))
    data = {
        "unlisted": {
            "no_caller": {"total": 1, "items": [{"path": "shop/pricing.py", "symbol": "total", "lines": "1-3"}]},
            "entered_by": {"total": 1, "items": [{"def": {"path": "shop/checkout.py", "symbol": "charge", "lines": "1-3"}}]},
            "layout_only": {"total": 1, "items": [{"path": "shop/report.py", "lines": "1-4"}]},
        }
    }

    assert unlisted_named(data, resolve) == {"shop/pricing.py::total", "shop/checkout.py::charge", "shop/report.py::build"}
    assert unlisted_named({"changed": []}, resolve) == frozenset()


def test_a_gap_in_the_reads_search_leaves_the_calls_claim_complete_and_the_reads_claim_open():
    truth = [relation("shop/checkout.py::charge"), relation("shop/report.py::build", "reads")]
    calls_gap = answer([], unresolved=None)
    calls_gap.targets[TARGET.key].gapped = {"reads"}

    cells, _ = compare(TARGET, truth, calls_gap)

    by_kind = {c["kind"]: c for c in cells}
    assert (by_kind["calls"]["incomplete_complete"], by_kind["calls"]["abstained"]) == (1, False)
    assert (by_kind["reads"]["incomplete_complete"], by_kind["reads"]["abstained"]) == (0, True)


def test_a_type_satisfying_a_changed_interface_inside_the_range_is_a_weak_caller_not_a_missing_one():
    iface = Definition("source.go", "interface", "Source", (), 3, 5, 3, 4, "()", "h", "s")
    impl = Definition("source.go", "struct", "source", (), 7, 9, 7, 4, "()", "h", "s")
    resolve = make_resolver(lambda path: [iface, impl] if path == "source.go" else [])
    # The shape the engine writes: the use sits in a changed definition and its binding is a dispatch candidate.
    found = parse_answer(
        {
            "schema": "diffctx.impact.v2",
            "definitions": [
                {
                    "path": "source.go",
                    "symbol": "Source",
                    "lines": "3-5",
                    "change": {"kind": "edited"},
                    "rows": [],
                    "possibly_also_changed": [{"path": "source.go", "lines": "7"}],
                    "coverage": {"calls": {"complete": True}, "reads": {"complete": True}},
                    "shed": {},
                }
            ],
            "empty": False,
            "summary": {"shed": 0},
            "coverage": {"scope": {"complete": True}, "limits": [], "unanalysed": {"total": 0, "items": []}},
            "unlisted": {},
        },
        resolve,
    )
    truth = [Relation(impl.key, iface.key, "overrides", 7, moved=("R14",))]

    cells, _ = compare(iface, truth, found)

    assert (cells[0]["truth"], cells[0]["tp_weak"], cells[0]["fn"], cells[0]["incomplete_complete"]) == (1, 1, 0, 0)


V2_DOCUMENT = "diffctx.impact.v2"


def test_a_definition_of_a_file_the_answer_reports_deleted_went_with_it_and_is_named_not_lost():
    """cli cc200ffd56: `deleted_modules` lists the file with its definition count and `inventory.deleted` its path."""
    gone = Definition("old/helpers.go", "function", "TestOld", (), 11, 69, 10, 5, "()", "h", "s")
    kept = Definition("old/other.go", "function", "TestKept", (), 1, 3, 0, 5, "()", "h", "s")
    listed = {"schema": V2_DOCUMENT, "deleted_modules": {"total": 1, "items": [{"path": "old/helpers.go", "definitions": 5}]}}
    inventory = {"schema": V2_DOCUMENT, "inventory": {"deleted": {"total": 1, "items": ["old/helpers.go"]}}}

    for data in (listed, inventory):
        answered = parse_answer(data, RESOLVE)
        assert missing_definition(gone, answered) is None
        assert missing_definition(kept, answered) is not None  # only the file it reports deleted


def test_a_definition_listed_as_also_changed_beside_another_is_named_even_when_it_has_no_entry():
    """httpx ef06f7d076: `Receive` rides in the `also_changed` of `Message` and appears nowhere else."""
    message = {"path": "tests/conftest.py", "symbol": "Message", "lines": "51-51", "also_changed": [{"path": "tests/conftest.py", "symbol": "Receive", "lines": "52-52"}, {"path": "tests/conftest.py", "lines": "53"}]}  # fmt: skip
    receive = Definition("tests/conftest.py", "variable", "Receive", (), 52, 52, 51, 0, "", "h", "s")
    send = Definition("tests/conftest.py", "variable", "Send", (), 53, 53, 52, 0, "", "h", "s")
    defs = {
        "tests/conftest.py": [
            Definition("tests/conftest.py", "variable", "Message", (), 51, 51, 50, 0, "", "h", "s"),
            receive,
            send,
        ]
    }
    answered = parse_answer({"schema": V2_DOCUMENT, "definitions": [message]}, make_resolver(lambda path: defs.get(path, [])))  # fmt: skip

    assert missing_definition(receive, answered) is None
    assert missing_definition(send, answered) is not None  # a bare site on its line is no name: it is still lost


def _help(path, container, start, end):
    return Definition(path, "function", "help", container, start, end, start - 1, 4, "()", f"h{start}", "s")


def test_a_symbol_that_names_its_container_resolves_only_to_a_definition_of_that_container():
    """click 405a5481: the engine's `Argument.help` (core.py 3746) is no `Command.help`, the only head `help` it overlaps."""
    core = "src/click/core.py"
    head = {core: [_help(core, ("Command",), 1100, 1110), _help(core, ("Parameter",), 2332, 2340)]}
    resolve = make_resolver(lambda path: head.get(path, []))

    assert resolve(core, "Argument.help", "3746-3750") == f"{core}::Argument.help"
    assert resolve(core, "Argument.help", None) == f"{core}::Argument.help"
    assert resolve(core, "Parameter.help", "2330-2341") == f"{core}::Parameter.help"
    assert (
        resolve(core, "Command.help", "3746-3750") == f"{core}::Command.help"
    )  # the container agrees, no snapshot holds the span
    assert (
        resolve(core, "src.click.core.Parameter.help", "2332-2332") == f"{core}::Parameter.help"
    )  # a longer path agrees from its end
    assert resolve(core, "`Parameter`.help", "2332-2332") == f"{core}::Parameter.help"


def test_a_bare_name_held_by_two_definitions_is_unresolved_unless_the_span_picks_one():
    core = "a.py"
    head = {core: [_help(core, ("A",), 1, 5), _help(core, ("B",), 10, 15)]}
    resolve = make_resolver(lambda path: head.get(path, []))

    assert resolve(core, "help", None) == "a.py::help"
    assert resolve(core, "help", "40-41") == "a.py::help"
    assert resolve(core, "help", "11-12") == "a.py::B.help"


def test_a_span_tie_between_equal_overlaps_resolves_to_the_narrower_definition_then_the_key_in_either_provider_order():
    outer, inner = _help("t.py", ("A",), 1, 20), _help("t.py", ("B",), 5, 10)
    both = [outer, inner]
    forward = make_resolver(lambda path: both if path == "t.py" else [])
    reversed_ = make_resolver(lambda path: both[::-1] if path == "t.py" else [])

    assert forward("t.py", "help", "5-10") == reversed_("t.py", "help", "5-10") == "t.py::B.help"
    same = [_help("t.py", ("A",), 1, 5), _help("t.py", ("B",), 1, 5)]
    assert make_resolver(lambda p: same)("t.py", "help", "1-5") == make_resolver(lambda p: same[::-1])("t.py", "help", "1-5")


def test_two_classes_with_the_same_member_are_judged_each_by_its_own_entry():
    """Naming `Argument.help` does not name the `Command.help` the oracle found changed: it stays missing, and the other way."""
    core = "src/click/core.py"
    command, parameter = _help(core, ("Command",), 1100, 1110), _help(core, ("Parameter",), 2332, 2340)
    defs = {core: [command, parameter]}
    resolve = make_resolver(lambda path: defs.get(path, []))
    named = {"path": core, "symbol": "Argument.help", "lines": "3746-3750", "change": {"kind": "added"}}

    said = parse_answer(_v2([named]), resolve)

    assert list(said.targets) == [f"{core}::Argument.help"]
    assert missing_definition(command, said)["entries_named_alike"] == [f"{core}::Argument.help"]
    assert missing_definition(parameter, said)["target"] == f"{core}::Parameter.help"
    both = parse_answer(_v2([named, {**named, "symbol": "Parameter.help", "lines": "2332-2340"}]), resolve)
    assert missing_definition(parameter, both) is None
    assert missing_definition(command, both) is not None


def test_one_name_in_two_files_is_named_by_the_entry_of_its_own_file_only():
    first, second = _help("one.py", ("A",), 1, 5), _help("two.py", ("A",), 1, 5)
    defs = {"one.py": [first], "two.py": [second]}
    resolve = make_resolver(lambda path: defs.get(path, []))
    named = {"path": "one.py", "symbol": "A.help", "lines": "1-5", "change": {"kind": "edited"}}

    said = parse_answer(_v2([named, named]), resolve)  # named twice: still one definition

    assert missing_definition(first, said) is None
    assert missing_definition(second, said)["entries_in_file"] == []


def test_a_definition_absent_from_the_answer_is_reported_with_its_key_the_negative_control():
    core = "m.py"
    present, absent = _help(core, ("A",), 1, 5), _help(core, ("B",), 10, 15)
    defs = {core: [present, absent]}
    resolve = make_resolver(lambda path: defs.get(path, []))
    said = parse_answer(_v2([{"path": core, "symbol": "A.help", "lines": "1-5", "change": {"kind": "edited"}}]), resolve)

    lost = [missing_definition(d, said) for d in (present, absent)]

    assert [r and r["target"] for r in lost] == [None, "m.py::B.help"]


def test_the_missing_set_is_the_same_for_any_order_of_the_answer_definitions_and_of_the_files():
    defs = [_help(f"f{n}.py", ("A",), 1, 5) for n in range(4)]
    refs = [{"path": d.path, "symbol": "A.help", "lines": "1-5", "change": {"kind": "edited"}} for d in defs[:2]]

    def lost(order, files):
        table = {d.path: [d] for d in files}
        said = parse_answer(_v2(order), make_resolver(lambda path: table.get(path, [])))
        return sorted(r["target"] for d in defs if (r := missing_definition(d, said)))

    assert lost(refs, defs) == lost(refs[::-1], defs[::-1]) == ["f2.py::A.help", "f3.py::A.help"]


def test_a_removed_method_is_not_read_as_the_lone_head_method_of_its_name_that_sits_elsewhere():
    """fd 84bf65e023: `Negations.from_arg_matches` (base lines 25-27) left; head holds `Exec.from_arg_matches` at 300-310."""
    head = {"cli.rs": [Definition("cli.rs", "function", "from_arg_matches", ("Exec",), 300, 310, 299, 4, "()", "h", "s")]}
    base = {"cli.rs": [Definition("cli.rs", "function", "from_arg_matches", ("Negations",), 25, 27, 24, 4, "()", "b", "t")]}
    resolve = make_resolver(lambda path: head.get(path, []), lambda path: base.get(path, []))

    assert resolve("cli.rs", "from_arg_matches", "25-27") == "cli.rs::Negations.from_arg_matches"
    assert resolve("cli.rs", "from_arg_matches", "301-305") == "cli.rs::Exec.from_arg_matches"
    assert (
        resolve("cli.rs", "from_arg_matches", "40-41") == "cli.rs::Exec.from_arg_matches"
    )  # no snapshot holds it: the lone name


def _v2(definitions=(), omitted=None):
    answered = {"schema": V2_DOCUMENT, "definitions": list(definitions), "empty": False, "summary": {"shed": 0}}
    return {**answered, "omitted": omitted} if omitted else answered


def test_a_function_the_answer_names_at_the_path_it_moved_to_is_named_not_lost():
    """echo bc37a3a792: `proxyHTTP` left proxy.go for the build-tagged proxy_1_11.go (edited) and proxy_1_11_n.go (added)."""
    gone = Definition("middleware/proxy.go", "function", "proxyHTTP", (), 190, 215, 189, 5, "()", "h", "s")
    arrived = [Definition(path, "function", "proxyHTTP", (), 12, 24, 11, 5, "()", "h", "s") for path in ("middleware/proxy_1_11.go", "middleware/proxy_1_11_n.go")]  # fmt: skip
    defs = {"middleware/proxy.go": [gone], **{d.path: [d] for d in arrived}}
    resolve = make_resolver(lambda path: defs.get(path, []))
    changed = [ChangedDefinition("removed", None, gone), *(ChangedDefinition("added", d, None) for d in arrived)]
    moved = {"path": "middleware/proxy_1_11.go", "symbol": "proxyHTTP", "lines": "12-24", "change": {"kind": "edited", "origin": "moved"}}  # fmt: skip
    added = {"path": "middleware/proxy_1_11_n.go", "symbol": "proxyHTTP", "lines": "11-13", "change": {"kind": "added"}}

    said = parse_answer(_v2([moved, added]), resolve)
    assert missing_definition(gone, said, paid=moved_payments(changed, said)) is None
    # Another file's same-named definition the answer does not say moved is no sign this one was kept in view.
    unsaid = parse_answer(_v2([added]), resolve)
    elsewhere = missing_definition(gone, unsaid, paid=moved_payments(changed, unsaid))
    assert elsewhere is not None and elsewhere["entries_named_alike"] == ["middleware/proxy_1_11_n.go::proxyHTTP"]


def _two_removals_one_arrival():
    """`run` left a.py and b.py (both removed whole); the answer states one `origin: moved` arrival of `run` in c.py."""
    gone = [Definition(path, "function", "run", (), 1, 3, 0, 4, "()", body, "s") for path, body in (("a.py", "x"), ("b.py", "y"))]
    arrival = Definition("c.py", "function", "run", (), 1, 3, 0, 4, "()", "y", "s")
    defs = {d.path: [d] for d in (*gone, arrival)}
    resolve = make_resolver(lambda path: defs.get(path, []))
    changed = [ChangedDefinition("removed", None, d) for d in gone] + [ChangedDefinition("added", arrival, None)]
    moved = {"path": "c.py", "symbol": "run", "lines": "1-3", "change": {"kind": "edited", "origin": "moved"}}
    return gone, changed, parse_answer(_v2([moved]), resolve)


def test_one_moved_arrival_pays_one_removal_of_its_name_the_one_with_its_body_first():
    gone, changed, said = _two_removals_one_arrival()

    assert moved_payments(changed, said) == {"b.py::run"}  # b.py's body is the arrival's
    assert missing_definition(gone[1], said, paid=moved_payments(changed, said)) is None
    assert missing_definition(gone[0], said, paid=moved_payments(changed, said)) is not None  # the other is still lost


def test_moved_payments_do_not_depend_on_the_order_of_the_changes_or_of_equal_bodies():
    gone, changed, said = _two_removals_one_arrival()
    same = [Definition(d.path, "function", "run", (), 1, 3, 0, 4, "()", "z", "s") for d in gone]
    tied = [*(ChangedDefinition("removed", None, d) for d in same), changed[-1]]

    assert moved_payments(list(reversed(changed)), said) == moved_payments(changed, said)
    assert moved_payments(tied, said) == moved_payments(list(reversed(tied)), said) == {"a.py::run"}  # no body agrees: key order


def test_a_moved_entry_pays_nothing_for_a_name_that_is_not_removed_or_for_an_arrival_the_change_does_not_hold():
    gone, changed, said = _two_removals_one_arrival()

    assert moved_payments([c for c in changed if c.head is None], said) == frozenset()  # no arrival among the changes
    assert moved_payments([c for c in changed if c.head is not None], said) == frozenset()  # nothing removed
    assert missing_definition(gone[0], said) is not None  # an answer scored with no payments covers no removal


def test_a_backtick_named_kotlin_definition_the_answer_names_without_backticks_is_the_same_definition():
    """kotlinpoet 17c2011001: the test `extension MemberName imported if name clash`, listed shed (default) and whole (uncapped)."""
    path = "kotlinpoet/src/test/java/com/squareup/kotlinpoet/MemberNameTest.kt"
    named = Definition(path, "method", "`extension MemberName imported if name clash`", ("MemberNameTest",), 566, 611, 565, 8, "()", "h", "s")  # fmt: skip
    resolve = make_resolver(lambda file: [named] if file == path else [])
    ref = {"path": path, "symbol": "extension MemberName imported if name clash", "lines": "566-611"}
    shed = _v2(omitted={"definitions": {"total": 1, "items": [{"def": ref, "shed": {}, "incomplete": True}]}})
    whole = _v2([{**ref, "change": {"kind": "edited"}}])

    assert resolve(path, ref["symbol"], ref["lines"]) == named.key
    assert [missing_definition(named, parse_answer(data, resolve)) for data in (shed, whole)] == [None, None]


def absences(truth, found):
    cells, _ = compare(TARGET, truth, found)
    return absence_claims(TARGET, cells, found)


def test_an_empty_closed_answer_claims_every_relation_absent_whether_or_not_a_truth_site_makes_a_cell():
    claim = absences([], answer([]))

    assert claim["target"] == TARGET.key and claim["false"] == []
    assert set(claim["absent"]) == set(KIND_PRIORITY)


def test_the_absence_a_truth_pair_contradicts_is_the_one_false_among_the_claims():
    claim = absences([relation("shop/checkout.py::charge", "reads")], answer([]))

    assert claim["false"] == ["reads"] and "calls" in claim["absent"]


def test_a_truth_pair_the_change_cannot_reach_contradicts_no_absence():
    folded = Relation("shop/report.py::build", TARGET.key, "calls", 3, rule="no-code-change")

    assert absences([folded], answer([]))["false"] == []


def test_an_answer_that_lists_a_caller_or_abstains_or_has_no_entry_states_no_absence():
    listed = answer([caller("shop/checkout.py", "charge", "1-3")])
    abstaining = answer([], unresolved="`total` is ambiguous: 3 python definitions")
    elsewhere = parse_answer(
        {"changed": [{"path": "shop/checkout.py", "symbol": "charge", "lines": "1-3", "callers": []}]}, RESOLVE
    )

    assert [absences([], found) for found in (listed, abstaining, elsewhere)] == [None, None, None]


def test_a_gap_in_one_search_leaves_only_its_group_out_of_the_absence_claim():
    gapped = answer([])
    gapped.targets[TARGET.key].gapped = {"calls"}

    claim = absences([relation("shop/checkout.py::charge")], gapped)

    assert set(claim["absent"]) == {"reads", "writes", "passes_as_value"} and claim["false"] == []


def test_a_stated_entry_is_a_disclosure_whether_or_not_a_caller_is_listed_beside_it():
    truth = [relation("shop/checkout.py::charge"), relation("shop/report.py::build")]
    entered = answer([caller("shop/checkout.py", "charge", "1-3")], entry='run as a script (if __name__ == "__main__")')

    cells, _ = compare(TARGET, truth, entered)

    assert (cells[0]["tp"], cells[0]["fn"], cells[0]["abstained"], cells[0]["incomplete_complete"]) == (1, 1, True, 0)


def test_a_class_the_answer_lists_as_also_changed_names_the_use_of_its_field_on_a_line_the_change_left_alone():
    holder = caller_def("shop/checkout.py", "Checkout", 1, 9)
    resolve = make_resolver(lambda path: [holder] if path == "shop/checkout.py" else [])
    stated = {"path": "shop/pricing.py", "symbol": "total", "lines": "1-3", "also_changed": [{"path": "shop/checkout.py", "symbol": "Checkout", "lines": "1-9"}]}  # fmt: skip
    listed = parse_answer({"schema": V2, "definitions": [stated]}, resolve)
    changed = {"shop/checkout.py": {2}}
    field = Relation("shop/checkout.py::Checkout.rate", TARGET.key, "reads", 6)

    cells, _ = compare(TARGET, [field], listed, changed)

    assert (cells[0]["tp"], cells[0]["fn"], cells[0]["incomplete_complete"]) == (1, 0, 0)
