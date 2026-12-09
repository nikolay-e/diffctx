#!/usr/bin/env python3
"""bisect_table.py <dir>: the CPU bisection's table from the shard jsons (`bisect-*.json`) in <dir>, oldest first.

Each row is a sha's instructions over 1.20.0's, measured in one job; `step` is a field's ratio to the previous row
that has one, so the epoch that brought a cost is the row whose step is large. A shard that could not be built or
measured shows its reason in place of numbers; the next row's step is taken against the last row that has them.
"""

import json
import sys
from pathlib import Path

FIELDS = ("locate", "pack", "impact", "symbol")
STEPPED = ("locate", "symbol")


def rows(directory):
    return sorted((json.loads(p.read_text()) for p in Path(directory).glob("bisect-*.json")), key=lambda r: r["n"])


def table(shards):
    header = ["n", "sha", "subject", *FIELDS, *(f"{f} step" for f in STEPPED), "note"]
    out = ["| " + " | ".join(header) + " |", "|" + "---|" * len(header)]
    last, steps = None, []
    for shard in shards:
        lead = [str(shard["n"]), shard["sha"][:9], shard.get("subject", "").replace("|", "/")[:60]]
        if "error" in shard:
            out.append("| " + " | ".join([*lead, *["-"] * (len(FIELDS) + len(STEPPED)), shard["error"]]) + " |")
        elif "locate" not in shard:
            drift = f"INVALID: 1.20.0 differs from itself by {shard['control_drift']:.3%}"
            out.append("| " + " | ".join([*lead, *["-"] * (len(FIELDS) + len(STEPPED)), drift]) + " |")
        else:
            step = {f: shard[f] / last[f] if last else None for f in STEPPED}
            steps.append((shard, step))
            cells = [f"{shard[f]:.4f}" for f in FIELDS] + ["-" if step[f] is None else f"{step[f]:.4f}" for f in STEPPED]
            out.append("| " + " | ".join([*lead, *cells, f"drift {shard['control_drift']:.3%}"]) + " |")
            last = shard
    for field in STEPPED:
        ranked = [(step[field], shard) for shard, step in steps if step[field] is not None]
        if ranked:
            ratio, shard = max(ranked, key=lambda pair: pair[0])
            out.append(f"\nLargest {field} step: x{ratio:.4f} at {shard['sha'][:9]} ({shard.get('subject', '')})")
    return "\n".join(out)


if __name__ == "__main__":
    print(table(rows(sys.argv[1])))
