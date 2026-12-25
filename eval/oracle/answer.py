"""What an engine answered about a change, as the scorer reads it: one shape, whatever the schema of the document.

`parse_answer` takes a `diffctx.impact.v1` document (the frozen adapter in `answer_v1.py`, which reads prose and
`path::symbol (lines)` strings) or a `diffctx.impact.v2` one (`answer_v2.py`, structured gaps and definition references).
"""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass, field

Resolver = Callable[[str, str | None, str | None], str]
# The kinds a row may state (schema v1 and v2): the vocabulary of the truth's relations.
ROW_KINDS = ("calls", "instantiates", "passes_as_value", "writes", "reads", "type_use", "overrides", "reexports", "imports")
V1, V2 = "diffctx.impact.v1", "diffctx.impact.v2"


def line_span(lines: str | None) -> tuple[int, int] | None:
    """`"12"` or `"12-30"` as inclusive first and last line; None for anything else."""
    first, _, last = str(lines or "").partition("-")
    try:
        return int(first), int(last or first)
    except ValueError:
        return None


@dataclass
class AnswerCaller:
    from_key: str
    evidence: str
    relation: str  # call | reference | reexports | also_changed
    kind: str | None = None  # the row's own kind (schema v1, a precise cell only): calls, type_use, ...
    folded_by: str | None = None  # the folding rule the engine applied to this row (Rev 12.1): it would not list it
    named: tuple[
        tuple[int, int], ...
    ] = ()  # the lines of its file the row names (v2): a site, or the span of a changed definition


@dataclass
class TargetAnswer:
    key: str
    callers: list[AnswerCaller] = field(default_factory=list)
    unresolved: str | None = None
    missed_in: list[str] = field(default_factory=list)
    gapped: set[str] = field(default_factory=set)  # the search groups (calls, reads) whose coverage names a gap (v2)
    callers_omitted: int = 0  # callers the answer cap dropped from this symbol: its list is a lower bound
    entry: str | None = None  # how the symbol is entered ("run as a script"): callers are not what reaches it


@dataclass
class Answer:
    targets: dict[str, TargetAnswer]
    limits: list[str]
    unanalysed: set[str]
    empty: bool
    # Definitions the cap shed whose names the answer also left out ("and N more"): any target it does not
    # list may be one of them.
    unnamed_omitted: int = 0
    # The same remainders per listing that left them (`omitted`, `no_caller`, ...): a count is about one set, never the sum
    # of two, and `unnamed_omitted` is only what the sets leave together.
    unnamed_by_set: dict[str, int] = field(default_factory=dict)
    # The definitions the cap shed that the answer names (`omitted.definitions`), as keys, and those it names more than once.
    omitted_definitions: list[str] = field(default_factory=list)
    duplicate_named: list[str] = field(default_factory=list)
    # Why the document cannot be read as an answer (no `definitions` list, a listing without its total): what it says of
    # a definition is then unknown, not absent.
    unreadable: list[str] = field(default_factory=list)
    # Callers the cap dropped (the answer's top-level `truncated`) that no entry attributes to a symbol, as 1.20.0's
    # answers do: every listed list may be one of the cut ones.
    truncated_unattributed: int = 0
    truncated: int = 0  # callers the cap dropped, wherever they were (the answer's top-level count)
    # Definitions it lists by name among the changed ones that use another entry's definition (a bare site is no name).
    also_changed_named: set[str] = field(default_factory=set)
    deleted: set[str] = field(default_factory=set)  # files it reports deleted: the definitions in them went with the file
    # Per file, the lines of the definitions it names, and whether they are base-side (a removal) or head-side lines.
    named_spans: dict[str, list[tuple[int, int, bool]]] = field(default_factory=dict)
    renamed: dict[str, list[str]] = field(
        default_factory=dict
    )  # per file, the head keys of the entries that state `origin: renamed`
    moved: set[str] = field(default_factory=set)  # the entries that state `origin: moved`: a definition named at its new path


def parse_answer(data: dict, resolve: Resolver) -> Answer:
    """The answer in the shape the scorer reads; the schema names the reader, a document without one is v1."""
    schema = data.get("schema", V1)
    if schema == V2:
        from answer_v2 import parse_v2

        return parse_v2(data, resolve)
    if schema == V1:
        from answer_v1 import parse_v1

        return parse_v1(data, resolve)
    raise ValueError(f"an impact answer of schema {schema!r}: this oracle reads {V1} and {V2}")
