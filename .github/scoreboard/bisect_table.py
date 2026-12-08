#!/usr/bin/env python3
"""bisect_table.py <dir>: the CPU bisection's table from the shard jsons (`bisect-*.json`) in <dir>, oldest first.

Each row is a sha's instructions over 1.20.0's, measured in one job; `step` is a field's ratio to the previous row
that has one, so the epoch that brought a cost is the row whose step is large. A shard that could not be built or
measured shows its reason in place of numbers; the next row's step is taken against the last row that has them.

`bisect_table.py profile <cell> <sha-a> <sha-b> <annotate-a> <annotate-b>`: the per-function view of one step.
"""

import json
import re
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


ENTRY = re.compile(r"^\s*([\d,]+)(?:\s+\(\s*[\d.]+%\))?\s+(\S.*)$")


def inclusive(annotated):
    """Function -> inclusive Ir from `callgrind_annotate --inclusive=yes` text, in the order printed.

    A function is its name alone: the file and the `[binary]` differ between builds, and the epoch moved code between
    files. Rust's `::h<hash>` and callgrind's cycle `'N` suffixes are dropped; same-named instances are summed.
    """
    found = {}
    for line in annotated.splitlines():
        entry = ENTRY.match(line)
        if not entry or "PROGRAM TOTALS" in entry[2]:
            continue
        name = re.sub(r"\s\[[^\[\]]*\]$", "", entry[2]).partition(":")[2]
        name = re.sub(r"(::h[0-9a-f]{16})?('\d+)?$", "", name) or entry[2]
        found[name] = found.get(name, 0) + int(entry[1].replace(",", ""))
    return found


def profile(cell, sha_a, sha_b, text_a, text_b, top=60, largest=40):
    """The cell's `top` inclusive-Ir functions per sha, then the `largest` differences (by size) b - a."""
    a, b = inclusive(text_a), inclusive(text_b)

    def fn(name):
        return "`" + name[:110].replace("`", "'").replace("|", "/") + "`"

    out = [f"## {cell}"]
    for sha, found in ((sha_a, a), (sha_b, b)):
        out += [f"\n### {sha[:9]}: top {top} by inclusive Ir\n", "| Ir | function |", "|---:|---|"]
        out += [f"| {ir:,} | {fn(name)} |" for name, ir in list(found.items())[:top]]
    out += [
        f"\n### {largest} largest differences, {sha_b[:9]} - {sha_a[:9]}\n",
        "| b - a | b / a | a | b | function |",
        "|---:|---:|---:|---:|---|",
    ]
    for name in sorted({*a, *b}, key=lambda n: -abs(b.get(n, 0) - a.get(n, 0)))[:largest]:
        ia, ib = a.get(name, 0), b.get(name, 0)
        out.append(f"| {ib - ia:+,} | {f'{ib / ia:.3f}' if ia else 'new'} | {ia:,} | {ib:,} | {fn(name)} |")
    return "\n".join(out)


if __name__ == "__main__":
    if sys.argv[1] == "profile":
        cell, sha_a, sha_b, path_a, path_b = sys.argv[2:]
        print(profile(cell, sha_a, sha_b, Path(path_a).read_text(), Path(path_b).read_text()))
    else:
        print(table(rows(sys.argv[1])))
