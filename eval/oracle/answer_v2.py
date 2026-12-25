"""The `diffctx.impact.v2` reader: structured gaps, `DefRef`s and ledgers, no prose to match.

Where v1 said a sentence (`unresolved`) v2 names a gap; where v1 wrote `path::symbol (lines)` v2 gives `{path, symbol,
lines}`; where v1 counted what the cap shed in a field per place v2 keeps one ledger (`shed`) and one listing
(`omitted.definitions`). The schema is described in MIGRATION.md; the rows' field names are the engine's.
"""

from __future__ import annotations

import json

from answer import ROW_KINDS, Answer, AnswerCaller, Resolver, TargetAnswer, line_span

ENTERED = "entered by a runner or the framework: callers not traced"
LAYOUT = "changed only in comments, formatting or position: callers not traced"
SHED = "omitted to fit the answer cap: callers not listed"
CLASSES = {"call": "call", "implementation": "call", "reference": "reference", "reexports": "reexports"}


def _ref_key(ref: dict, resolve: Resolver) -> str:
    """The definition a `DefRef` names; without a symbol the engine knows only where it is."""
    if ref.get("symbol"):
        return resolve(ref["path"], ref["symbol"], ref.get("lines"))
    by_span = getattr(resolve, "by_span", None)
    return by_span(ref["path"], ref.get("lines", "")) if by_span else resolve(ref["path"], None, None)


def _span(ref: dict) -> tuple[tuple[int, int], ...]:
    span = line_span(ref.get("lines"))
    return (span,) if span else ()


def _remainder(name: str, listing: object, unreadable: list[str]) -> int:
    """What a listing counts and does not name: its total less the items shown. A listing without a numeric total says nothing."""
    total, items = (listing.get("total"), listing.get("items", [])) if isinstance(listing, dict) else (None, None)
    if not isinstance(total, int) or not isinstance(items, list):
        unreadable.append(f"listing `{name}` has no total and items")
        return 0
    return max(0, total - len(items))


def _remainders(
    data: dict, targets: dict[str, TargetAnswer], resolve: Resolver, unreadable: list[str]
) -> tuple[dict, list[tuple[str, str | None]]]:
    """What each listing counts and names nowhere, by listing; the cap-shed definitions it does name join `targets`, shed.
    Every listing counts its whole total and names the first items: the rest is counted, named nowhere."""
    by_set: dict[str, int] = {}
    named: list[tuple[str, str | None]] = []  # key and lines: one name may be several definitions of a file
    omitted = data.get("omitted")
    if omitted:
        listing = omitted.get("definitions") if isinstance(omitted, dict) else None
        by_set["omitted"] = _remainder("omitted", listing, unreadable)
        for item in (listing or {}).get("items", []):
            gone_key = _ref_key(item["def"], resolve)
            named.append((gone_key, item["def"].get("lines")))
            gone = targets.setdefault(gone_key, TargetAnswer(gone_key))
            gone.unresolved = gone.unresolved or SHED
            gone.callers_omitted += _shed_total(item.get("shed", {}))
    for name, listing in data.get("unlisted", {}).items():
        if listing:
            by_set[name] = _remainder(name, listing, unreadable)
    return by_set, named


def _shed_total(shed: dict) -> int:
    return sum(int(shed.get(kind, 0) or 0) for kind in ("resolved", "candidate", "name"))


def _row(row: dict, resolve: Resolver) -> AnswerCaller:
    stated = row.get("kind") if row.get("kind") in ROW_KINDS else None
    return AnswerCaller(
        _ref_key(row, resolve),
        row.get("standing", "resolved"),
        CLASSES.get(row.get("class", "call"), "call"),
        stated,
        row.get("folded_by"),
        tuple((site, site) for site in row.get("sites") or ()),
    )


def _note_span(spans: dict[str, list[tuple[int, int, bool]]], ref: dict, removed: bool) -> None:
    span = line_span(ref.get("lines"))
    if span and ref.get("path"):
        spans.setdefault(ref["path"], []).append((*span, removed))


def parse_v2(data: dict, resolve: Resolver) -> Answer:
    targets: dict[str, TargetAnswer] = {}
    attributed = False
    for definition in data.get("definitions", []):
        key = resolve(definition["path"], definition.get("symbol"), definition.get("lines"))
        target = targets.setdefault(key, TargetAnswer(key))
        coverage = definition.get("coverage", {})
        searched = {group: coverage.get(group, {}).get("gaps", []) for group in ("calls", "reads")}
        # The definition's own `gaps` repeat both groups' (the engine's `coverage()`); one the groups do not name is about
        # every relation. A group's gap leaves only that group's relations open (`compare.relation_group`).
        gaps = [gap for gap in definition.get("gaps", []) if all(gap not in found for found in searched.values())]
        if gaps:  # a search that left a gap says what it did not cover, in the words of the closed vocabulary
            target.unresolved = target.unresolved or ", ".join(sorted({gap["kind"] for gap in gaps}))
        target.gapped |= {group for group, found in searched.items() if found}
        shed = _shed_total(definition.get("shed", {}))
        target.callers_omitted += shed
        attributed = attributed or shed > 0
        target.entry = definition.get("entry") or target.entry
        target.callers += [_row(row, resolve) for row in definition.get("rows", [])]
        # A use inside a definition the range changes: structured, so it needs no parsing. One whose binding is only a
        # candidate (a type that satisfies the changed interface by its method set) is listed apart: a weak caller.
        for field, evidence in (("also_changed", "resolved"), ("possibly_also_changed", "candidate")):
            target.callers += [
                AnswerCaller(_ref_key(ref, resolve), evidence, "also_changed", named=_span(ref))
                for ref in definition.get(field, [])
            ]
    unreadable = [] if isinstance(data.get("definitions"), list) else ["no `definitions` list"]
    by_set, named_omitted = _remainders(data, targets, resolve, unreadable)
    attributed = attributed or bool(data.get("omitted"))
    unnamed = sum(by_set.values())
    unlisted = data.get("unlisted", {})
    # A definition the answer files under a role or a layout-only change says what it does not trace: it claims no
    # absence of callers.
    for entered in unlisted.get("entered_by", {}).get("items", []):
        role_key = _ref_key(entered["def"], resolve)
        role = targets.setdefault(role_key, TargetAnswer(role_key))
        role.unresolved = role.unresolved or ENTERED
    for ref in unlisted.get("layout_only", {}).get("items", []):
        layout_key = _ref_key(ref, resolve)
        layout = targets.setdefault(layout_key, TargetAnswer(layout_key))
        layout.unresolved = layout.unresolved or LAYOUT
    coverage = data.get("coverage", {})
    stopped = [gap for gap in coverage.get("scope", {}).get("gaps", []) if gap["kind"] == "stopped"]
    shed_all = int(data.get("summary", {}).get("shed", 0) or 0)
    spans: dict[str, list[tuple[int, int, bool]]] = {}
    listed: set[str] = set()
    renamed: dict[str, list[str]] = {}
    moved: set[str] = set()
    for definition in data.get("definitions", []):
        removed = (definition.get("change") or {}).get("kind") == "removed"
        _note_span(spans, definition, removed)
        if (definition.get("change") or {}).get("origin") == "renamed":
            renamed.setdefault(definition["path"], []).append(_ref_key(definition, resolve))
        if (definition.get("change") or {}).get("origin") == "moved":
            moved.add(_ref_key(definition, resolve))
        for ref in (*definition.get("also_changed", []), *definition.get("possibly_also_changed", [])):
            _note_span(spans, ref, False)
            if ref.get("symbol"):
                listed.add(_ref_key(ref, resolve))
    for listing in unlisted.values():
        for item in (listing or {}).get("items", []):
            _note_span(spans, item.get("def", item), False)
    deleted = {item["path"] for item in (data.get("deleted_modules") or {}).get("items", [])}
    deleted |= set(((data.get("inventory") or {}).get("deleted") or {}).get("items", []))
    return Answer(
        targets=targets,
        limits=[json.dumps(limit, sort_keys=True) for limit in [*coverage.get("limits", []), *stopped]],
        unanalysed={u.get("path", "") for u in coverage.get("unanalysed", {}).get("items", [])},
        empty=bool(data.get("empty", False)),
        unnamed_omitted=unnamed,
        unnamed_by_set={name: count for name, count in sorted(by_set.items()) if count},
        omitted_definitions=sorted(key for key, _ in named_omitted),
        duplicate_named=sorted({key for key, lines in named_omitted if named_omitted.count((key, lines)) > 1}),
        unreadable=unreadable,
        truncated_unattributed=0 if attributed else shed_all,
        truncated=shed_all,
        deleted=deleted,
        also_changed_named=listed,
        named_spans=spans,
        renamed=renamed,
        moved=moved,
    )
