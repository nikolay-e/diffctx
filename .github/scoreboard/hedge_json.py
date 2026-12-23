#!/usr/bin/env python3
"""hedge_json.py <out> <sha> [<dest>]: the `hedge` gate's evidence from hedge_compare.py's output in <out>.

cases        rows of cases.tsv: impact and symbol cases both binaries were asked.
regressions  transitions labelled REGRESSION (a right answer of 1.20.0 became a hedge or lost a right row).
share_delta  the head's share of listed targets answered exactly as the case expects, minus 1.20.0's. A target
             counts once per case; a binary that failed a case answers none of its targets, and the case's
             target count is the larger of the two sides' (both ask the same targets).
"""

import json
import re
import sys
from pathlib import Path

EXACT = re.compile(r"targets_exact=(\d+)/(\d+)")


def read_cases(tsv):
    lines = tsv.read_text().splitlines()
    names = lines[0].split("\t")[1:]
    rows = []
    for line in lines[1:]:
        cells = line.split("\t")
        rows.append(dict(zip(names, cells[1:], strict=False)))
    return rows


def share(rows, side):
    exact = listed = 0
    for row in rows:
        counts = {name: EXACT.search(cell) for name, cell in row.items() if name in ("BASE", "HEAD")}
        totals = [int(m.group(2)) for m in counts.values() if m]
        listed += max(totals, default=0)
        mine = counts.get(side)
        exact += int(mine.group(1)) if mine else 0
    return exact / listed if listed else None


def main():
    out, sha = Path(sys.argv[1]), sys.argv[2]
    dest = Path(sys.argv[3]) if len(sys.argv) > 3 else out / "hedge.json"
    rows = read_cases(out / "cases.tsv")
    transitions = [json.loads(line) for line in (out / "transitions.jsonl").read_text().splitlines() if line]
    evidence = {
        "sha": sha,
        "cases": len(rows),
        "regressions": sum(t["label"] == "REGRESSION" for t in transitions),
    }
    base, head = share(rows, "BASE"), share(rows, "HEAD")
    if base is not None and head is not None:
        evidence["share_delta"] = round(head - base, 6)
        evidence["share_head"], evidence["share_1_20_0"] = round(head, 6), round(base, 6)
    dest.write_text(json.dumps(evidence, indent=2) + "\n")
    print(json.dumps(evidence))


if __name__ == "__main__":
    main()
