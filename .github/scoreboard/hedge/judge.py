"""The case's own expectations, read against a normalized answer.

Ports the matching of tests/common/oracle/{model,judge}.rs that the hedge
comparison needs: Node.covers, relation pairing (resolution, sites, from),
exactness per (target, family), and the coverage / unknowns / partial expectations.
Not ported: text-form checks, lists (stale, contracts, untested, ...), decoys.
"""

import re


def last_segment(symbol):
    return re.split(r"[.:]", symbol)[-1]


def is_identifier(text):
    return bool(re.fullmatch(r"[^\W\d][\w$]*|\$[\w$]*", text))


class Node:
    __slots__ = ("path", "symbol")

    def __init__(self, path, symbol=None):
        self.path, self.symbol = path, symbol

    @classmethod
    def parse(cls, text):
        if "::" in text:
            path, symbol = text.split("::", 1)
            return cls(path, symbol)
        return cls(text, None)

    @classmethod
    def target(cls, text):
        if "::" not in text and is_identifier(text):
            return cls("", text)
        return cls.parse(text)

    def key(self):
        return (self.path, self.symbol)

    def __hash__(self):
        return hash(self.key())

    def __eq__(self, other):
        return self.key() == other.key()

    def __str__(self):
        if self.symbol is None:
            return self.path
        return self.symbol if not self.path else f"{self.path}::{self.symbol}"

    def covers(self, found):
        if self.path and self.path != found.path:
            return False
        if self.symbol is None:
            return True
        have = found.symbol
        if have is None:
            return False
        want = self.symbol
        if have == want:
            return True

        def sep(s):
            return bool(re.search(r"[.:]", s))

        return (not sep(have) or not sep(want)) and last_segment(want) == last_segment(have)

    def is_member_of(self, found):
        """`Owner.member` against a row from `Owner`: a field's declared type is a use by the class that holds it."""
        if self.symbol is None or found.symbol is None or not self.path or self.path != found.path:
            return False
        split = max(self.symbol.rfind("."), self.symbol.rfind(":"))
        if split < 0:
            return False
        owner = self.symbol[:split].rstrip(":")
        return found.symbol in (owner, last_segment(owner))


class Rel:
    """One relation: from -> to, with resolution, sites and the family."""

    __slots__ = ("fallback", "frm", "kind", "loose", "resolution", "sites", "to")

    def __init__(self, frm, to, kind, resolution, sites, loose=False, fallback=False):
        self.frm, self.to, self.kind = frm, to, kind
        self.resolution, self.sites = resolution, list(sites)
        self.loose, self.fallback = loose, fallback

    @property
    def family(self):
        return "tests" if self.kind == "tests_reach" else "code"

    def show(self):
        lines = f", line {'+'.join(map(str, self.sites))}" if self.sites else ""
        return f"{self.frm} -{self.kind}-> {self.to} [{self.resolution}{lines}]"


def resolution_of(standing):
    return {
        "resolved": "resolved",
        "reexport": "resolved",
        "candidate": "candidate",
    }.get(standing, "unresolved")


def kind_of(cls):
    return {
        "reference": "reads",
        "implementation": "overrides",
        "reexports": "reexports",
    }.get(cls, "calls")


def answer_relations(norm):
    """(relations, folded) the way engine.rs::extract builds them. A row folded by
    the `untyped-receiver` rule stays a relation: the text says "possible". A user the
    range changes too (`also_changed`) is a `fallback` relation: it meets a want no row meets."""
    rels, folded = [], []
    for d in norm["defs"].values():
        to = Node(d["path"], d["symbol"])
        for row in d["rows"]:
            standing = row["standing"]
            cls = row["cls"]
            evidence = "reexport" if cls == "reexports" else standing
            if standing == "name":
                continue
            frm = Node(row["path"], row["symbol"])
            rel = Rel(frm, to, kind_of(cls), resolution_of(evidence), row["sites"])
            fb = row["folded_by"]
            if fb and fb != "untyped-receiver":
                folded.append((rel, fb))
                continue
            rels.append(rel)
            for test, name in row["tests"]:
                rels.append(Rel(Node(test or "", name), frm, "tests_reach", "resolved", []))
        for missed in d["missed_in"]:
            rels.append(Rel(Node(missed["path"]), to, "calls", "unresolved", missed["lines"]))
        for key, resolution in (("also_changed", "resolved"), ("possibly_also_changed", "candidate")):
            for user in d.get(key) or []:
                rels.append(Rel(Node(user["path"], user["symbol"]), to, "calls", resolution, user["sites"], fallback=True))
    rels += _path_relations(norm)
    return rels, folded


def _path_relations(norm):
    """The path-shaped statements of the answer, in engine.rs::extract's order: stale and named-by
    references to a path, the rows that spell a name no file defines, the reads of a collection."""
    refs = norm.get("refs") or []
    rels = []
    for kind, resolution in (("stale", "resolved"), ("named", "resolved"), ("named_key", "candidate")):
        rels += [Rel(Node(r[1]), Node(r[2]), "references_path", resolution, [r[3]]) for r in refs if r[0] == kind and r[2]]
    if norm.get("symbol"):
        rels += [Rel(Node(path), Node(norm["symbol"]), "calls", "candidate", [line]) for path, line in norm.get("spelled") or []]
    for _, path, collection, line in (r for r in refs if r[0] == "collection" and r[2]):
        under = f"content/{collection}/"
        for file in norm.get("changed_files") or []:
            if file.startswith(under) or f"/{under}" in file:
                rels.append(Rel(Node(path), Node(file), "reads", "resolved", [line]))
    return rels


def compile_expect(case):
    expect = case.get("expect") or {}
    rels, listed = [], set()
    for spec in expect.get("relations") or []:
        to = Node.parse(spec["to"])
        fam = "tests" if spec["kind"] == "tests_reach" else "code"
        listed.add((to, fam))
        site = spec.get("site")
        rels.append(
            Rel(
                Node.parse(spec["from"]),
                to,
                spec["kind"],
                spec.get("resolution", "resolved"),
                [site] if site else [],
            )
        )
    for target, froms in (expect.get("callers") or {}).items():
        to = Node.target(target)
        listed.add((to, "code"))
        for frm in froms:
            rels.append(Rel(Node.parse(frm), to, "calls", "resolved", [], loose=True))
    for file, tests in (expect.get("tested_by") or {}).items():
        to = Node.parse(file)
        listed.add((to, "tests"))
        for t in [tests] if isinstance(tests, str) else tests:
            rels.append(Rel(Node.parse(t), to, "tests_reach", "resolved", []))
    return rels, listed


def pairs(want, got):
    tests = want.kind == "tests_reach"
    from_ok = (
        want.frm.covers(got.frm)
        or (want.kind == "type_use" and want.frm.is_member_of(got.frm))
        or (got.kind == "references_path" and got.frm.symbol is None and want.frm.path == got.frm.path)
    )
    sites_ok = (tests and not got.sites) or all(s in got.sites for s in want.sites)
    return from_ok and (want.kind == "reexports") == (got.kind == "reexports") and want.resolution == got.resolution and sites_ok


def folded_stands_for(want, folded):
    rel, rule = folded
    kinds = {
        "declared-type": {"type_use"},
        "override-not-run": {"overrides"},
        "imports-a-body": {"imports", "reexports"},
    }.get(rule, set())
    if want.loose or want.kind not in kinds:
        return False
    as_wanted = Rel(rel.frm, rel.to, want.kind, rel.resolution, rel.sites)
    return want.to.covers(rel.to) and pairs(want, as_wanted)


def target_exact(case, wants, listed, rels, folded, target, fam):
    """True when the answer's relations to `target` in `fam` are exactly the
    expected ones (extra rows count when `exact`, the default)."""
    exact = (case.get("expect") or {}).get("exact", True)
    expected = [w for w in wants if w.to == target and w.family == fam]
    actual = [a for a in rels if target.covers(a.to) and a.family == fam and not a.fallback]
    users = [a for a in rels if target.covers(a.to) and a.family == fam and a.fallback]
    taken = [False] * len(actual)
    for want in expected:
        hits = 0
        for i, got in enumerate(actual):
            if (taken[i] and not want.sites) or not pairs(want, got):
                continue
            taken[i] = True
            hits += 1
            if want.frm.symbol is not None:
                break
        if hits == 0 and any(folded_stands_for(want, f) for f in folded):
            hits = 1
        if hits == 0 and any(pairs(want, u) for u in users):
            hits = 1
        if hits == 0:
            return False
    if exact and not all(taken):
        return False
    return True


REMOVED_CONTRACTS = {"removed_api", "removed"}


def own_gaps(d):
    """The gaps the answer states under definitions[].gaps: the only ones the case judge reads as unknowns."""
    return [g for g in d["gaps"] if g.get("own")]


def gapped(d):
    return bool(own_gaps(d) or d["missed_in"])


def run_disclosure(norm):
    """A limit, an unanalysed or withheld file, or a name no file defines. A cap that sheds definitions is
    a gap of its own, not a disclosure of the run."""
    return bool(set(norm["run_gaps"]) - {"omitted"})


def discloses(norm):
    return run_disclosure(norm) or "omitted" in norm["run_gaps"] or any(gapped(d) for d in norm["defs"].values())


def unknowns_of(norm):
    """(node, class) of every unknown: an `unaccounted` gap is a claim about files, not an unknown of the definition;
    what the cap sheds whole is an unknown of no class."""
    said = [(node_of(d), g["cls"]) for d in norm["defs"].values() for g in own_gaps(d) if g["cls"] != "unaccounted"]
    if "omitted" in norm["run_gaps"]:
        said.append((Node("(changed definitions)"), None))
    return said


def declared_kinds(groups):
    """The gap kinds `expect.partial` declares for a definition, over its calls and reads groups."""
    kinds = set()
    for reasons in groups.values():
        kinds.update([reasons] if isinstance(reasons, str) else reasons)
    return kinds


class Verdicts:
    """What the case says about one binary's answer, per target and per row."""

    def __init__(self, case, norm):
        self.case, self.norm = case, norm
        self.wants, self.listed = compile_expect(case)
        self.rels, self.folded = answer_relations(norm)
        exp = case.get("expect") or {}
        self.coverage = {Node.target(k): v for k, v in (exp.get("coverage") or {}).items()}
        self.unknowns = None if exp.get("unknowns") is None else {Node.target(k): v for k, v in exp["unknowns"].items()}
        self.partial = {Node.target(k): declared_kinds(v) for k, v in (exp.get("partial") or {}).items()}

    def targets_for(self, d):
        node = Node(d["path"], d["symbol"])
        return [(t, f) for (t, f) in self.listed if t.covers(node)]

    def candidate_files(self, d):
        """The files the case lists as the `from` of a candidate or unresolved code relation to the
        definition (the corpus gate's `candidate_files`): a gap whose every site lies in them is set aside."""
        node = Node(d["path"], d["symbol"])
        return {w.frm.path for w in self.wants if w.family == "code" and w.resolution != "resolved" and w.to.covers(node)}

    def _cov_keys(self, d):
        node = Node(d["path"], d["symbol"])
        return [k for k in self.coverage if k.covers(node)]

    def _unk_keys(self, d):
        if self.unknowns is None:
            return []
        node = Node(d["path"], d["symbol"])
        return [k for k in self.unknowns if k.covers(node)]

    def relations_ok(self, d):
        """None when no relation expectation names the definition."""
        pairs_ = self.targets_for(d)
        if not pairs_:
            return None
        return all(target_exact(self.case, self.wants, self.listed, self.rels, self.folded, t, f) for t, f in pairs_)

    def coverage_ok(self, d, answer_partial):
        """None when the case states no coverage for the definition."""
        keys = self._cov_keys(d)
        if not keys:
            return None
        for key in keys:
            for kind, expected in self.coverage[key].items():
                found = "partial" if (answer_partial or (kind == "tests_reach" and not self.norm["tests_known"])) else "complete"
                if found != expected:
                    return False
        return True

    def expects_complete(self, d):
        """The case states coverage for the definition, and every group it states is complete."""
        states = {state for key in self._cov_keys(d) for state in self.coverage[key].values()}
        return states == {"complete"}

    def expects_unknown(self, d):
        return bool(self._unk_keys(d))

    def declared_partial(self, d):
        """The gap kinds the case declares under `partial` for the definition; None when it declares none."""
        node = Node(d["path"], d["symbol"])
        found = [kinds for key, kinds in self.partial.items() if key.covers(node)]
        return set().union(*found) if found else None

    def expects_partial(self, d):
        if self.declared_partial(d) is not None:
            return True
        for key in self._cov_keys(d):
            if "partial" in self.coverage[key].values():
                return True
        return self.expects_unknown(d) or bool((self.case.get("expect") or {}).get("discloses") and (d["gaps"] or d["missed_in"]))

    def row_expected(self, d, row):
        """(listed, matches): whether the case lists the definition's relations,
        and whether `row` (as this answer states it) matches an expected one."""
        node = Node(d["path"], d["symbol"])
        wants = [
            w
            for w in self.wants
            if w.family == "code" and w.to.covers(node) and any(t == w.to and f == "code" for t, f in self.listed)
        ]
        listed = any(f == "code" and t.covers(node) for t, f in self.listed)
        if not listed:
            return False, None
        rel = Rel(
            Node(row["path"], row["symbol"]),
            node,
            kind_of(row["cls"]),
            resolution_of("reexport" if row["cls"] == "reexports" else row["standing"]),
            row["sites"],
        )
        return True, any(pairs(w, rel) for w in wants)


def _listed_nodes(expect, key):
    return [Node.target(x) for x in (expect.get(key) or [])]


def names(wanted, found):  # the harness's compare_set: a bare path names the file's own row
    if wanted.symbol is None and wanted.path:
        return wanted.path == found.path and found.symbol is None
    return wanted.covers(found)


def presence_ok(verdicts, node, present):
    """Whether the case's `changed` (impact) or `definitions` (symbol) list agrees
    with the definition being named or not; None when the case lists none."""
    expect = verdicts.case.get("expect") or {}
    key = "changed" if verdicts.case.get("mode") == "impact" else "definitions"
    if expect.get(key) is None:
        return None

    wanted = any(names(w, node) for w in _listed_nodes(expect, key))
    if present and not wanted:
        return not expect.get("exact", True)  # only an exact list objects to an extra name
    return present == wanted or (present and wanted)


def contract_ok(verdicts, path, present):
    expect = verdicts.case.get("expect") or {}
    if path in (expect.get("contracts") or []):
        return present
    if path in (expect.get("not_contracts") or []):
        return not present
    return None


def ref_ok(verdicts, kind, path, present):
    expect = verdicts.case.get("expect") or {}
    yes, no = ("stale", "not_stale") if kind == "stale" else ("named_by", "not_named_by")
    if path in (expect.get(yes) or []):
        return present
    if path in (expect.get(no) or []):
        return not present
    return None


def case_red(verdicts):  # noqa: C901
    """A partial port of the oracle's verdict: relations per target, the changed
    or definitions list, coverage and unknowns. Text checks, decoys and the
    stale/named/contract/untested lists are not ported, so a red the oracle
    finds only there reads green here."""
    v, n = verdicts, verdicts.norm
    expect = v.case.get("expect") or {}
    for t, f in v.listed:
        if not target_exact(v.case, v.wants, v.listed, v.rels, v.folded, t, f):
            return True
    touched = [node_of(d) for d in n["defs"].values()]
    if v.case.get("mode") == "impact":
        touched += [Node.parse(u) for u in n["unlisted"]]
        touched += [Node(path, symbol) for path, symbol, kind in n["contracts"] if kind in REMOVED_CONTRACTS]
    key = "changed" if v.case.get("mode") == "impact" else "definitions"
    if expect.get(key) is not None:
        wanted = _listed_nodes(expect, key)
        if any(not any(names(w, a) for a in touched) for w in wanted):
            return True
        if expect.get("exact", True) and any(not any(names(w, a) for w in wanted) for a in touched):
            return True
    gone = [node_of(d) for d in n["defs"].values() if d["change"] == "removed"]
    gone += [Node(path, symbol) for path, symbol, kind in n["contracts"] if kind in REMOVED_CONTRACTS]
    if any(Node.target(kept).covers(found) for kept in expect.get("not_removed", ()) for found in gone):
        return True
    for key_node, kinds in v.coverage.items():
        defs = [d for d in n["defs"].values() if key_node.covers(node_of(d))]
        if not defs:
            return True
        partial = any(gapped(d) for d in defs) or run_disclosure(n)
        for kind, want in kinds.items():
            found = "partial" if (partial or (kind == "tests_reach" and not n["tests_known"])) else "complete"
            if found != want:
                return True
    if v.unknowns is not None:
        said = unknowns_of(n)
        if not v.unknowns and said:
            return True
        for key_node, cls in v.unknowns.items():
            if not any(key_node.covers(nd) and c == cls for nd, c in said):
                return True
    if expect.get("never_empty") and n["empty"]:
        return True
    if expect.get("discloses") and not discloses(n):
        return True
    return False


def node_of(d):
    return Node(d["path"], d["symbol"])
