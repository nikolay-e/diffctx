#!/usr/bin/env python3
"""cpu_json.py <perf-dir> <sha> [<dest>]: the `cpu_vs_1_20_0` gate's evidence from perf.sh's callgrind files.

Each field is the head's instructions over 1.20.0's for one cell: locate (locate-ppr-narrow), pack (pack-ego-wide),
impact (impact-narrow), symbol. When 1.20.0 differs from itself by more than 1% on any cell the reading is invalid:
no ratio is written and the exit status is 2.
"""

import json
import re
import sys
from pathlib import Path

FIELDS = {"locate": "locate-ppr-narrow", "pack": "pack-ego-wide", "impact": "impact-narrow", "symbol": "symbol"}
NOISE_BOUND = 0.01


def total(path):
    return int(re.search(r"^(?:totals|summary): (\d+)", path.read_text(), re.M).group(1))


def main():
    out, sha = Path(sys.argv[1]), sys.argv[2]
    dest = Path(sys.argv[3]) if len(sys.argv) > 3 else out / "cpu_vs_1_20_0.json"
    ratios, noise, lines = {}, 0.0, ["| cell | 1.20.0 Ir | head Ir | head / 1.20.0 | 1.20.0 twice |", "|---|---:|---:|---:|---:|"]
    for field, cell in FIELDS.items():
        old, control, new = (total(out / f"{cell}-{tag}.cg") for tag in ("old", "control", "new"))
        ratios[field] = new / old
        noise = max(noise, abs(control / old - 1))
        lines.append(f"| {cell} | {old:,} | {new:,} | {new / old:.4f} | {control / old - 1:+.3%} |")
    valid = noise <= NOISE_BOUND
    lines.append(
        f"\n1.20.0 against itself: worst {noise:.3%} ({'valid' if valid else 'INVALID: over 1%, no number here counts'})"
    )
    evidence = {"sha": sha, "control_drift": round(noise, 6)}
    if valid:
        evidence.update({field: round(ratio, 6) for field, ratio in ratios.items()})
    dest.write_text(json.dumps(evidence, indent=2) + "\n")
    print("\n".join(lines))
    sys.exit(0 if valid else 2)


if __name__ == "__main__":
    main()
