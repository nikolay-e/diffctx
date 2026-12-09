#!/usr/bin/env python3
"""determinism_json.py <out> <sha> [<dest>]: the `determinism` gate's evidence from determinism.sh's output.

cells             cells answered at every thread count without a failure or an empty answer.
runs              thread counts each of those cells ran at.
mismatched        measured cells whose answers differ (`latency` and `provenance` dropped) between thread counts.
symbol_spread     (max - min) / min of the symbol cell's callgrind instructions across the thread counts; left out
                  when a callgrind run failed.
"""

import json
import re
import sys
from pathlib import Path

DROPPED = ("latency", "provenance")


def normal(path):
    doc = json.loads(path.read_text())
    if isinstance(doc, dict):
        for key in DROPPED:
            doc.pop(key, None)
    return json.dumps(doc, sort_keys=True)


def main():
    out, sha = Path(sys.argv[1]), sys.argv[2]
    dest = Path(sys.argv[3]) if len(sys.argv) > 3 else out / "determinism.json"
    threads = out.joinpath("threads.txt").read_text().split()
    names = sorted(p.stem for p in (out / "answers" / threads[0]).glob("*.json"))
    measured, mismatched, failed = 0, [], []
    for name in names:
        files = [out / "answers" / t / f"{name}.json" for t in threads]
        if any(f.with_name(f.name + ".rc").exists() or not f.exists() or f.stat().st_size == 0 for f in files):
            failed.append(name)
            continue
        measured += 1
        if len({normal(f) for f in files}) > 1:
            mismatched.append(name)
    evidence = {"sha": sha, "cells": measured, "runs": len(threads), "mismatched": len(mismatched)}
    totals = []
    for t in threads:
        cg = out / "cg" / f"symbol-{t}.cg"
        found = re.search(r"^(?:totals|summary): (\d+)", cg.read_text(), re.M) if cg.exists() else None
        if found:
            totals.append(int(found.group(1)))
    if len(totals) == len(threads):
        evidence["symbol_spread"] = round((max(totals) - min(totals)) / min(totals), 6)
    dest.write_text(json.dumps(evidence, indent=2) + "\n")
    print(json.dumps(evidence))
    print(f"instructions by thread count: {dict(zip(threads, totals, strict=False))}")
    for label, group in (("mismatched", mismatched), ("failed", failed)):
        for name in group:
            print(f"{label}: {name}")


if __name__ == "__main__":
    main()
