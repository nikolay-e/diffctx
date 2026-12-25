#!/usr/bin/env python3
"""git_processes_json.py <test-log> <rc> <sha> [<dest>]: the `git_processes` gate's evidence from the output of
`cargo test --release -p diffctx --test git_processes -- --nocapture`.

The test prints one line per cell, `<cell>: <few> git processes on the small repository, <many> on the large (ceiling
<n>)`, also inside its failure message. A cell's field is its count on the large repository; a cell the log does not
name is left out.
"""

import json
import re
import sys
from pathlib import Path

LINE = re.compile(r"^(impact|pack|locate|symbol): (\d+) git processes on the small repository, (\d+) on the large", re.M)


def main():
    log, rc, sha = Path(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
    dest = Path(sys.argv[4]) if len(sys.argv) > 4 else log.with_name("git_processes.json")
    evidence = {"sha": sha, "rc": rc}
    for cell, _few, many in LINE.findall(log.read_text(errors="replace")):
        evidence[cell] = int(many)
    dest.write_text(json.dumps(evidence, indent=2) + "\n")
    print(json.dumps(evidence))


if __name__ == "__main__":
    main()
