"""Score one diffctx answer (impact or --symbol) against the oracle's relations for one target definition."""

from __future__ import annotations

import re
from collections.abc import Callable, Iterable, Mapping

from answer import Answer, AnswerCaller, Resolver, TargetAnswer, line_span
from answer import parse_answer as parse_answer  # the scorer's callers read answers through this module
from answer_v2 import _ref_key
from changed import ChangedDefinition
from model import MODULE, Definition, Relation, without_span

CONSTRUCTORS = {"__init__", "constructor"}

KIND_PRIORITY = ("calls", "instantiates", "passes_as_value", "writes", "reads", "type_use", "overrides", "reexports", "imports")
CALL_KINDS = {"calls", "instantiates"}
# The engine searches calls and reads apart (`coverage.calls`, `coverage.reads`); a relation of neither is open to every gap.
SEARCHED_AS = {
    "calls": "calls",
    "instantiates": "calls",
    "overrides": "calls",
    "reads": "reads",
    "writes": "reads",
    "passes_as_value": "reads",
}
# A `reexport` row is a module that re-exports the definition: resolved evidence, relation `reexports`.
EVIDENCE_RANK = {"resolved": 2, "reexport": 2, "candidate": 1}
SURE = {"resolved", "reexport"}
# A missing definition an omission count covers without naming it: nothing says whom it covers.
COUNT_ONLY_COVER = "count_only_cover"
# `untyped-receiver` folds a candidate: weak evidence shown as a count, no claim that the change cannot reach it.
NOT_A_CLAIM = {"untyped-receiver"}


def _overlap(definition: Definition, span: tuple[int, int]) -> bool:
    return definition.start <= span[1] and span[0] <= definition.end


def _overlapping_lines(definition: Definition, span: tuple[int, int]) -> int:
    return max(0, min(span[1], definition.end) - max(span[0], definition.start) + 1)


_GENERICS = re.compile(r"<[^<>]*>")


def _container_parts(symbol: str) -> tuple[list[str], str]:
    """A symbol as the containers named before its name, and its name: `Argument.help` is (`Argument`,) and `help`."""
    *outer, name = symbol.replace("::", ".").split(".")
    return _plain(outer), name.strip("`")


def _plain(parts: Iterable[str]) -> list[str]:
    """Container names as a symbol and a definition may each spell them: no backticks, pointer marks or type arguments."""
    return [p for p in (_GENERICS.sub("", part).strip("`()*& ") for part in parts) if p]


def _agrees(definition: Definition, container: list[str]) -> bool:
    """The definition's containers and the symbol's are one path read from either end; a symbol naming none agrees with all."""
    if not container:
        return True
    have = _plain(definition.container)
    return bool(have) and (have[-len(container) :] == container or container[-len(have) :] == have)


def make_resolver(*providers: Callable[[str], list[Definition]]) -> Resolver:
    """Map diffctx's (path, symbol, lines) to the AST definition key the oracle uses. A symbol that names its container
    resolves only to a definition of that container, so a removed `Argument.help` is not read as `Command.help`."""

    def resolve(path: str, symbol: str | None, lines: str | None) -> str:
        if not symbol:
            return f"{path}::{MODULE}"
        container, name = _container_parts(symbol)
        span = line_span(lines)
        fallback = None
        for provider in providers:
            # Kotlin keeps a name's backticks; the engine's symbol drops them.
            named = [d for d in provider(path) if d.name.strip("`") == name and _agrees(d, container)]
            if not named:
                continue
            if span:
                best = min(named, key=lambda d: (-_overlapping_lines(d, span), d.span, d.key))
                if _overlap(best, span):
                    return best.key
            if len({d.key for d in named}) == 1:
                if not span:
                    return named[0].key
                fallback = fallback or named[0].key  # none of them at the span: another snapshot may hold it
        return fallback or f"{path}::{symbol}"

    def by_span(path: str, lines: str) -> str:
        """The definition a bare `path:lines` names: the narrowest one holding the span, else the one overlapping most."""
        span = line_span(lines)
        for provider in providers:
            defs = provider(path)
            holding = [d for d in defs if span and d.start <= span[0] and span[1] <= d.end]
            if holding:
                return min(holding, key=lambda d: d.end - d.start).key
            overlapping = [d for d in defs if span and d.start <= span[1] and span[0] <= d.end]
            if overlapping:
                return max(overlapping, key=lambda d: min(span[1], d.end) - max(span[0], d.start)).key
        return f"{path}::{MODULE}"

    resolve.by_span = by_span  # type: ignore[attr-defined]
    return resolve


def best_kind(relations: list[Relation]) -> str:
    kinds = {r.kind for r in relations}
    return next((k for k in KIND_PRIORITY if k in kinds), "reads")


def _strongest(callers: list[AnswerCaller]) -> dict[str, AnswerCaller]:
    """One row per caller: the surest evidence, and among equals a listed row over a folded one, so a pair counts as folded
    only when every row the answer has for it is."""

    best: dict[str, AnswerCaller] = {}
    for c in callers:
        if c.from_key not in best or _rank(c) > _rank(best[c.from_key]):
            best[c.from_key] = c
    return best


def _rank(caller: AnswerCaller) -> tuple[int, bool]:
    return EVIDENCE_RANK.get(caller.evidence, 0), not caller.folded_by


def _under(callers: list[AnswerCaller], key: str) -> list[AnswerCaller]:
    return [c for c in callers if c.from_key == key]


def _in_file(callers: list[AnswerCaller], path: str) -> list[AnswerCaller]:
    return [c for c in callers if c.from_key.partition("::")[0] == path]


def _names(caller: AnswerCaller, path: str, site: int, changed: Mapping[str, set[int]], holder: str) -> bool:
    """The answer names `site`: a row by one of its `sites`, an `also_changed` definition by a changed line of it. The engine
    lists that definition whole, so an unchanged line inside its span is a line the answer says nothing of, unless the
    definition holds the user: the engine lifts a field's use to its class, which then stands for it."""
    holds = without_span(holder).startswith(f"{without_span(caller.from_key)}.")
    lines = changed.get(path, ()) if caller.relation == "also_changed" and not holds else None
    return any(first <= site <= last and (lines is None or site in lines) for first, last in caller.named)


def _naming(
    callers: list[AnswerCaller], path: str, sites: list[int], changed: Mapping[str, set[int]], holder: str
) -> AnswerCaller | None:
    """The surest row or `also_changed` ref of `path` that names one of `sites`, whatever key it files the caller under:
    the oracle keys a use to the definition that encloses it, the engine to the nearest binding, member or container."""
    named = [c for c in _in_file(callers, path) if any(_names(c, path, site, changed, holder) for site in sites)]
    return max(named, key=_rank, default=None)


def _wrong_sites(rows: list[AnswerCaller], truth: list[Relation]) -> bool:
    """Rows that stand for a truth pair under another key still name sites of their own: one the truth has no use at is a claim
    of its own, and a wrong one."""
    uses = {(r.from_key.partition("::")[0], r.site) for r in truth}
    return any(
        c.relation != "also_changed" and (c.from_key.partition("::")[0], first) not in uses for c in rows for first, _ in c.named
    )


def relation_group(kind: str) -> str | None:
    return SEARCHED_AS.get(kind)


def open_for(kind: str, reported: TargetAnswer | None) -> bool:
    """The answer names a gap in the search that covers `kind`, or in every search for a relation neither covers."""
    group = relation_group(kind)
    return bool(reported and reported.gapped and (group is None or group in reported.gapped))


def _blank_cell(target: str, kind: str) -> dict:
    return {
        "target": target,
        "kind": kind,
        "truth": 0,
        "tp": 0,
        "tp_weak": 0,
        "fn": 0,
        "fp": 0,
        "fp_weak": 0,
        "kind_mismatches": 0,
        "truth_affected": 0,  # truth pairs the folding table does not fold for this change
        "tp_affected": 0,
        "folded": 0,  # truth pairs the engine marked folded
        "false_fold": 0,  # ... of which the oracle says the change affects: the gate is 0
        "abstained": False,
        "reported": False,  # the answer has an entry for the target: only then does its silence claim anything
        "listed": False,  # the answer lists a caller for the target, inside the diff or not
        "incomplete_complete": 0,  # affected truth pairs of the cell an answer that calls itself complete lists nowhere
        "fcn": False,
    }


COUNTING_BASIS = (
    "complete is counted per changed definition and relation group (calls, reads), not per answer: a gap an answer names for "
    "one group of a definition leaves its other group complete, while limits and truncation of the whole answer abstain all of it"
)


def incomplete_complete(complete: bool, status: str, affected: bool) -> bool:
    """The safety row: the answer is complete for (definition, relation) while a truth pair the change can reach is in
    neither its rows nor its candidates (`fn`). Silence about what the change cannot reach is no false claim."""
    return complete and status == "fn" and affected


def false_complete_negative(incomplete: int, listed: bool) -> bool:
    """A false complete negative is the special case of that row where the answer lists no caller of the definition."""
    return incomplete > 0 and not listed


def entry_for(target: Definition, answer: Answer) -> TargetAnswer | None:
    """The answer's entry for `target`; a constructor is reported as its class: its callers build the class."""
    found = answer.targets.get(target.key)
    constructor = next((name for name in CONSTRUCTORS if without_span(target.key).endswith(f".{name}")), None)
    if found is None and constructor:
        return answer.targets.get(without_span(target.key).removesuffix(f".{constructor}"))
    return found


def _in_fold_row(target: Definition, answer: Answer) -> bool:
    """The answer lists the definition as a row it folds: it names it, so it did not lose it."""
    return any(
        caller.folded_by and caller.from_key == target.key for entry in answer.targets.values() for caller in entry.callers
    )


def unlisted_named(data: dict, resolve: Resolver) -> frozenset[str]:
    """The definitions a v2 answer names in any of its `unlisted` lists (no caller, called only in the diff, entered by a
    role, layout only): it filed them apart from its entries, it did not lose them. An item is a definition reference, or
    wraps one under `def`."""
    refs = (item for listing in (data.get("unlisted") or {}).values() for item in (listing or {}).get("items", []))
    return frozenset(_ref_key(ref, resolve) for ref in (item.get("def", item) for item in refs) if ref.get("path"))


def moved_payments(changed: Iterable[ChangedDefinition], answer: Answer) -> frozenset[str]:
    """The removed definitions an `origin: moved` entry accounts for: one arrival pays one removal of its qualified name,
    the one with its body first, else the first by key. Entries are taken in key order, so the pairing does not depend on the
    order the answer or the file list came in."""
    changes = list(changed)
    arrivals = {c.head.key: c.head for c in changes if c.head is not None}
    unpaid = sorted((c.base for c in changes if c.head is None and c.base is not None), key=lambda d: d.key)
    paid: set[str] = set()
    for key in sorted(answer.moved):
        arrival = arrivals.get(key)
        if arrival is None:
            continue
        same = [d for d in unpaid if d.qualname == arrival.qualname]
        if same:
            removed = min(same, key=lambda d: (d.body_hash != arrival.body_hash, d.key))
            unpaid.remove(removed)
            paid.add(removed.key)
    return frozenset(paid)


def missing_definition(
    target: Definition, answer: Answer, unlisted: frozenset[str] = frozenset(), paid: frozenset[str] = frozenset()
) -> dict | None:
    """A changed definition the answer says nothing of: no entry, no fold row naming it, no `unlisted` item naming it, no
    `also_changed` listing of it, no entry that states it moved there under its name, no disclosure that its file went
    unanalysed or was deleted. None where the answer names it.

    The record holds what classifies it: the answer's entries that may be the same definition under another key (an
    identity mismatch: same file, or the same name elsewhere) and what else the answer says about itself. With none, it is
    an engine loss.
    """
    if (
        entry_for(target, answer) is not None
        or target.key in unlisted
        or target.path in answer.unanalysed
        or target.path in answer.deleted
        or _in_fold_row(target, answer)
        or target.key in answer.also_changed_named
        or target.key in paid
    ):
        return None
    named = [key for key in answer.targets if without_span(key).rpartition("::")[2].split(".")[-1] == target.name]
    return {
        "target": target.key,
        "path": target.path,
        "entries": len(answer.targets),
        "entries_in_file": sorted(key for key in answer.targets if key.partition("::")[0] == target.path),
        "entries_named_alike": sorted(named),
        "answer_empty": answer.empty,
        "limits": len(answer.limits),
    }


def silent_loss(missing: list[dict], answer: Answer) -> dict:
    """The safety row of one answer: the definitions it lost without a word.

    The answer counts the definitions it shed without naming them (`unnamed_omitted`); that many of the missing ones are
    covered by the count (`covered_by_count`), though which ones it cannot say, so the cover proves nothing by identity and
    the row is `unverified`. The rest are silent. Every missing definition stays listed beside the count, so a reader sees
    what the number was made of, and `unnamed_by_set` says which listing each remainder came from.

    An answer that cannot be read says nothing: its definitions are unknown, not lost, so `silent` is 0 and `unverified`
    carries why. Names the answer lists twice (`duplicate_named`) make the count a claim about one input counted twice.
    """
    unreadable = bool(answer.unreadable)
    covered = 0 if unreadable else min(len(missing), answer.unnamed_omitted)
    reasons = [
        *(f"unreadable answer: {why}" for why in answer.unreadable[:1]),
        *(["duplicate named omitted items"] if answer.duplicate_named else []),
        *([COUNT_ONLY_COVER] if covered else []),
    ]
    return {
        "missing": len(missing),
        "unnamed_omitted": answer.unnamed_omitted,
        "covered_by_count": covered,
        "silent": 0 if unreadable else len(missing) - covered,
        "unnamed_by_set": dict(answer.unnamed_by_set),
        "omitted_definitions": list(answer.omitted_definitions),
        "duplicate_named": list(answer.duplicate_named),
        "cap_hit": _cap_hit(answer),
        "unverified": reasons,
        "definitions": missing,
    }


def _cap_hit(answer: Answer) -> bool:
    """The answer cap shed something: a count, a name, or callers of an entry."""
    return bool(
        answer.unnamed_omitted
        or answer.truncated
        or answer.omitted_definitions
        or any(entry.callers_omitted for entry in answer.targets.values())
    )


def abstains(target: Definition, answer: Answer, reported: TargetAnswer | None, callers: Mapping[str, AnswerCaller]) -> bool:
    """The answer is partial for `target`, whatever the relation."""
    # A symbol the cap cut callers from, or shed whole (its stub carries an "omitted ..." reason in `unresolved`),
    # is a partial answer: the listed callers count, the missing truth is abstention.
    abstained = (
        bool(answer.limits)
        or answer.truncated_unattributed > 0
        or target.path in answer.unanalysed
        or bool(reported and (reported.unresolved or reported.missed_in or reported.callers_omitted))
        or (reported is None and answer.unnamed_omitted > 0)
    )
    # A stated `entry` (a role the callers cannot name) discloses what the list leaves out, whatever else is listed;
    # `truncated` does so only where nothing else is listed.
    return abstained or bool(reported and reported.entry) or (not callers and answer.truncated > 0)


def compare(
    target: Definition, truth: list[Relation], answer: Answer, changed: Mapping[str, set[int]] | None = None
) -> tuple[list[dict], list[dict]]:
    """Per-kind cells for `target` and one detail row per relation pair, for adjudication.

    A pair is (caller, target). Pairs whose every truth relation sits inside the diff are not scored, in either
    direction: diffctx reports callers outside the diff. `changed` holds the changed lines of each file, on the truth's side:
    an `also_changed` definition names only those.
    """
    changed = changed or {}
    grouped: dict[str, list[Relation]] = {}
    for relation in truth:
        grouped.setdefault(relation.from_key, []).append(relation)
    ignored = {k for k, rels in grouped.items() if all(r.in_diff for r in rels)}
    scored = {k: [r for r in rels if not r.in_diff] for k, rels in grouped.items() if k not in ignored}
    reported = entry_for(target, answer)
    listed = reported.callers if reported else []
    callers = _strongest(listed)
    # Answer rows that stand for a truth pair under another key: no false positive, except at sites the truth has no use at.
    claimed: set[str] = set()
    abstained = abstains(target, answer, reported, callers)
    # An answer with no entry for the target says nothing of it: a symbol it found no definition of ("named in N file(s), a
    # textual match"), a nested definition it reports under its container. Only an entry claims anything, so only one can be
    # complete, and only for the relations whose search it did not leave a gap in.
    cells: dict[str, dict] = {}
    details: list[dict] = []

    def cell(kind: str) -> dict:
        return cells.setdefault(kind, _blank_cell(target.key, kind))

    for from_key, relations in scored.items():
        kind = best_kind(relations)
        path = from_key.partition("::")[0]
        if kind == "imports" and _in_file(listed, path):
            continue  # a static import is no row by design: the file is named by its uses of the target
        row = cell(kind)
        row["truth"] += 1
        affected = any(r.rule is None for r in relations)
        row["truth_affected"] += affected
        caller = callers.get(from_key) or _naming(listed, path, [r.site for r in relations], changed, from_key)
        if caller is None:
            row["fn"] += 1
            status, evidence = "fn", None
        else:
            claimed.add(caller.from_key)
            status, evidence = ("tp" if caller.evidence in SURE else "tp_weak"), caller.evidence
            row[status] += 1
            false_fold = bool(caller.folded_by) and caller.folded_by not in NOT_A_CLAIM and affected
            row["folded"] += bool(caller.folded_by)
            row["false_fold"] += false_fold
            row["tp_affected"] += affected and status == "tp" and not caller.folded_by
            row["kind_mismatches"] += _kind_mismatch(kind, caller)
        shown = next((r for r in relations if r.kind == kind), relations[0])
        folded_by = caller.folded_by if caller else None
        complete = reported is not None and not abstained and not open_for(kind, reported)
        incomplete = incomplete_complete(complete, status, affected)
        row["incomplete_complete"] += incomplete
        details.append(
            _detail(
                status,
                from_key,
                target,
                shown,
                kind,
                evidence,
                reported,
                affected=affected,
                folded_by=folded_by,
                incomplete=incomplete,
            )
        )
    for from_key, caller in callers.items():
        if (
            from_key in scored
            or from_key in ignored
            or (from_key in claimed and not _wrong_sites(_under(listed, from_key), truth))
        ):
            continue
        kind = caller.kind or {"call": "calls", "reexports": "reexports"}.get(caller.relation, "reads")
        moved = ["R14"] if caller.relation == "also_changed" else []
        if kind == "calls" and _constructs(target):
            kind, moved = "instantiates", [*moved, "R10"]  # a call that builds a class is an instantiation
        status = "fp" if caller.evidence in SURE else "fp_weak"
        cell(kind)[status] += 1
        details.append(_detail(status, from_key, target, None, kind, caller.evidence, reported, moved))
    for row in cells.values():
        row["abstained"] = abstained or open_for(row["kind"], reported)
        row["reported"] = reported is not None
        row["listed"] = bool(callers)
        row["fcn"] = false_complete_negative(row["incomplete_complete"], bool(callers))
    return list(cells.values()), details


def absence_claims(target: Definition, cells: list[dict], answer: Answer) -> dict | None:
    """What the answer says unconditionally of `target`: the relations it states closed and empty (nothing listed, no gap
    in their search), and which of those a truth pair the change reaches contradicts. This is the PRECISE shadow: a claim
    needs no truth site, so it is counted where `compare` makes no cell. `cells` are `compare`'s for the same pair."""
    reported = entry_for(target, answer)
    callers = _strongest(reported.callers if reported else [])
    if reported is None or callers or abstains(target, answer, reported, callers):
        return None
    absent = [kind for kind in KIND_PRIORITY if not open_for(kind, reported)]
    contradicted = {cell["kind"] for cell in cells if cell["incomplete_complete"]}
    return (
        {"target": target.key, "absent": absent, "false": [kind for kind in absent if kind in contradicted]} if absent else None
    )


def _kind_mismatch(kind: str, caller: AnswerCaller) -> bool:
    """The engine's row names another kind than the truth's: its own `kind` when it states one, else call against not-call."""
    if caller.relation == "also_changed":
        return False
    if caller.kind is not None:
        return caller.kind != kind and not (caller.kind in CALL_KINDS and kind in CALL_KINDS)
    return (kind in CALL_KINDS) != (caller.relation == "call")


def _constructs(target: Definition) -> bool:
    return target.kind == "class" or target.name in CONSTRUCTORS


def _detail(
    status: str,
    from_key: str,
    target: Definition,
    relation: Relation | None,
    kind: str,
    evidence: str | None,
    reported: TargetAnswer | None,
    moved: list[str] | None = None,
    affected: bool | None = None,
    folded_by: str | None = None,
    incomplete: bool = False,
) -> dict:
    return {
        "verdict": status,
        "from": from_key,
        "to": target.key,
        "kind": kind,
        "site": relation.site if relation else None,
        "moved": list(relation.moved) if relation else moved or [],
        "affected": affected,
        "folded_by": folded_by,
        "false_fold": bool(folded_by) and folded_by not in NOT_A_CLAIM and bool(affected),
        "incomplete_complete": incomplete,
        "rule": relation.rule if relation else None,
        "evidence": evidence,
        "target_decorated": target.decorated,
        "unresolved": reported.unresolved if reported else None,
    }
