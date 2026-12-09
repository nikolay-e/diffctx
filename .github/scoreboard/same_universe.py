#!/usr/bin/env python3
"""same_universe.py <checkout> <rev>: exit 1 when the checkout's rule files differ from <rev>'s tree.

The tool reads `.gitignore` and `.diffctx/ignore` (any depth) and `.git/info/exclude`. A binary that judges the working
tree and one that judges the analysed tree see different candidate universes when these differ, so a cell measured
on such a checkout compares two inputs, not two binaries (the narrow fixture: 235 files against 2976).
"""

import os
import subprocess
import sys
from pathlib import Path

RULE_NAMES = (".gitignore", ".diffctx/ignore")


def is_rule(rel):
    return any(rel == name or rel.endswith("/" + name) for name in RULE_NAMES)


def git(checkout, *args):
    return subprocess.run(["git", "-C", str(checkout), *args], check=True, capture_output=True).stdout


def working_tree_rules(checkout):
    found = {}
    for here, dirs, files in os.walk(checkout):
        dirs[:] = [d for d in dirs if d != ".git"]
        for name in files:
            path = Path(here, name)
            rel = path.relative_to(checkout).as_posix()
            if is_rule(rel):
                found[rel] = path.read_bytes()
    return found


def tree_rules(checkout, rev):
    names = git(checkout, "ls-tree", "-r", "-z", "--name-only", rev).decode().split("\0")
    return {n: git(checkout, "cat-file", "blob", f"{rev}:{n}") for n in names if n and is_rule(n)}


def info_exclude_rules(checkout):
    path = Path(git(checkout, "rev-parse", "--path-format=absolute", "--git-path", "info/exclude").decode().strip())
    if not path.is_file():
        return []
    return [ln for ln in path.read_text(errors="replace").splitlines() if ln.strip() and not ln.startswith("#")]


def differences(checkout, rev):
    work, tree = working_tree_rules(checkout), tree_rules(checkout, rev)
    out = [f"{p}: in the working tree only" for p in sorted(work.keys() - tree.keys())]
    out += [f"{p}: in {rev} only" for p in sorted(tree.keys() - work.keys())]
    out += [f"{p}: contents differ from {rev}" for p in sorted(work.keys() & tree.keys()) if work[p] != tree[p]]
    out += [f".git/info/exclude: {ln!r} is a working-tree-only rule" for ln in info_exclude_rules(checkout)]
    return out


def main():
    checkout, rev = Path(sys.argv[1]), sys.argv[2]
    found = differences(checkout, rev)
    if found:
        print(f"{checkout} is not one universe with {rev}: no ratio from it counts", file=sys.stderr)
        print("\n".join(f"  {line}" for line in found), file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
